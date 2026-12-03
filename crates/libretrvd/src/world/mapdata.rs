//! The map-data connection, the client's third connection of a world login
//! (docs/research/s2b-s7a-login-anatomy.md sections 4 and 5).
//!
//! It opens with `WORLD_POST_LOGIN_ACK {account, nonce, login-finished token}` and no handshake,
//! parsed within the strict pre-authentication limits ([`crate::protocol::PRE_AUTH_LIMITS`]).
//! trvd checks the three values against the session (the token and nonce of the world login,
//! single use, compared in constant time) and answers `WORLD_POST_LOGIN_ACK_ACK {0: 1}` at once.
//! The hub entry's map data ([`super::content::HubEntry::map_data_messages`]) follows
//! [`crate::protocol::MAP_DATA_AFTER_WORLD_DATA`] after the world connection has sent
//! `WORLD_DATA` ([`crate::sessions::WorldGrant::world_data_sent`]), as the official server did:
//! ack-ack at once, `WORLD_DATA` 0.1 to 0.2 s later, the first map batch 1.2 to 1.4 s after that
//! (OBSERVED, docs/research/s2b-s7a-login-anatomy.md section 4.1).
//!
//! For a hub with columns of its own the world host encodes the entry's columns in the variant
//! its protection switch puts in force ([`super::host::WorldHost::entry_map_data`]); the
//! connection waits for it however busy the world's thread is, so that the entry's columns go
//! out once, from the model, and never as captured first and again at the join (the client allows
//! its world login 120 s, FACT: FUN_14043bda0).
//!
//! After the entry's map data, every frame goes out compressed (flag 1, one zlib stream) unless
//! `world.map_deflate` is off: the official server sent its map-data frames flag 1, all but its
//! `WORLD_MAP_DATA` (OBSERVED, s2b-s7a-login-anatomy.md section 8); the client inflates by the
//! flag, whatever the frame holds, as it takes trvd's flag-1 `WORLD_PLAYER_FULL_DATA` on the world
//! connection, which the official server sent flag 0. Whatever the world host has queued goes out
//! in one write and shares a frame, so that a batch of streamed columns is one frame, as the
//! official server sent them.
//!
//! The connection lives as long as the player's world connection
//! ([`crate::protocol::MAP_DATA_LIFETIME`], OBSERVED). No keepalive, as the official server sends
//! none; it pings with [`crate::protocol::mapdata_ping`] (first after
//! `timeouts.mapdata_first_ping`, then every `timeouts.mapdata_ping`) and the client echoes each
//! ping (OBSERVED, docs/research/s1-capture-results.md section 4.2). The client only echoes, with
//! no watchdog (FACT), so a longer period saves bytes; trvd reads the echoes for the map round trip
//! of `trvctl` and the telemetry only.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Message, RawMessage};
use libretrv_store::{WorldId, mask_glyph_id};
use libretrv_world::EntityId;
use tokio::time::{Instant, MissedTickBehavior};
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, trace, warn};
use zeroize::Zeroize;

use super::columns;
use super::host::OutboxReader;
use super::{Instance, log_end};
use crate::protocol::{self, MAP_DATA_AFTER_WORLD_DATA, MAP_DATA_LIFETIME, MapDataLifetime};
use crate::server::Shared;
use crate::store_actor::{StoreGone, WorldHandle};
use crate::type_name;

pub(super) async fn serve(
    shared: &Arc<Shared>,
    instance: &Arc<Instance>,
    mut conn: crate::net::Conn,
    first: RawMessage,
) {
    let opened = Instant::now();
    let limits = conn.parse_limits();
    let (glyph, mut nonce, mut token) = match wire::WorldPostLoginAck::from_raw_owned(first, limits)
    {
        Ok(ack) => (ack.account_id, ack.session_nonce, ack.login_finished_token),
        Err(error) => {
            info!(%error, "WORLD_POST_LOGIN_ACK does not decode; closing");
            return;
        }
    };
    // The frame carried the login-finished token and the nonce.
    conn.scrub_last_segment();
    let login = shared
        .registry
        .mapdata_login(glyph, instance.world.id, nonce, token);
    nonce.zeroize();
    token.zeroize();
    let grant = match login {
        Ok(grant) => grant,
        Err(reason) => {
            conn.end_reason("login_refused");
            info!(
                glyph = %mask_glyph_id(&glyph.to_string()),
                %reason,
                "map-data login refused; closing"
            );
            return;
        }
    };
    if let Some(tally) = conn.tally() {
        let world = crate::telemetry::world_label(&instance.world);
        tally.in_world(world, None, grant.session.tag, None);
    }
    conn.logged_in();
    conn.count_for(grant.session.account.id);
    if let Err(error) = conn.send(&protocol::post_login_ack_ack()).await {
        log_end(&error);
        return;
    }
    // The map data follows the world connection's WORLD_DATA (module docs). The client sends
    // nothing here meanwhile.
    let world_data = async {
        grant.world_data_sent.cancelled().await;
        tokio::time::sleep(MAP_DATA_AFTER_WORLD_DATA).await;
    };
    tokio::select! {
        () = world_data => {}
        () = grant.game.cancelled() => {
            conn.end_reason("world_ended");
            debug!("the world connection ended before the map data; closing the map-data connection");
            return;
        }
        () = shared.shutdown.cancelled() => {
            conn.end_reason("shutdown");
            return;
        }
    }
    let entry = instance.entry(&grant.session, grant.entity);
    let mut map_data = instance.current_entry().map_data_messages(&entry);
    // The hub's columns go out in the variant its protection switch puts in force, which the
    // world host knows and records for the player's join; an adventure world's are its model's
    // (module docs).
    if instance.columns {
        let entity = EntityId(grant.entity);
        let made = entry_map_data(&instance.host, instance.world.id, entity, map_data);
        map_data = tokio::select! {
            made = made => match made {
                Ok(map_data) => map_data,
                Err(StoreGone) => {
                    conn.end_reason("host_gone");
                    debug!("the world host is gone; closing the map-data connection");
                    return;
                }
            },
            () = grant.game.cancelled() => {
                conn.end_reason("world_ended");
                debug!("the world connection ended before the map data; closing the map-data connection");
                return;
            }
            () = shared.shutdown.cancelled() => {
                conn.end_reason("shutdown");
                return;
            }
        };
    }
    // A stub the world's model did not fill (the world has no map columns, or the column does not
    // encode) is no column the client could take: it goes, and the client, whose manifest lists
    // it, waits for it at "Entering World".
    let unfilled = columns::drop_stubs(&mut map_data);
    if unfilled > 0 {
        warn!(
            world = %instance.world.id,
            columns = unfilled,
            "map columns the entry's manifest lists went without their ground: the client waits \
             for them at \"Entering World\""
        );
    }
    if let Err(error) = conn.send_all(&map_data).await {
        log_end(&error);
        return;
    }
    debug!(entity = grant.entity, "map data sent");
    if MAP_DATA_LIFETIME == MapDataLifetime::CloseAfterMapData {
        conn.end_reason("map_data_sent");
        return;
    }
    if shared.map_deflate {
        conn.deflate_sends();
    }
    let period = shared.timeouts.mapdata_ping;
    let mut ping = tokio::time::interval_at(opened + shared.timeouts.mapdata_first_ping, period);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut pings = Pings::default();
    // What the world host sends after the entry's map data: block changes, columns as the
    // player moves ([`super::host::map_outbox`]). Only the first map-data login of a world login
    // gets it.
    let mut inbox = grant.map_inbox;
    let fell_behind = inbox.as_ref().map(|inbox| inbox.fell_behind().clone());
    loop {
        let step = tokio::select! {
            () = grant.game.cancelled() => {
                conn.end_reason("world_ended");
                debug!("the world connection ended; closing the map-data connection");
                break;
            }
            () = shared.shutdown.cancelled() => {
                conn.end_reason("shutdown");
                break;
            }
            () = cancelled(fell_behind.as_ref()) => {
                conn.end_reason("fell_behind");
                info!("the client stopped reading map data; closing its map-data connection");
                break;
            }
            frame = next_frame(&mut inbox) => match frame {
                Some(frame) => {
                    let frames = ready_frames(frame, inbox.as_mut());
                    let frames: Vec<&[RawMessage]> = frames.iter().map(Vec::as_slice).collect();
                    conn.send_frames(&frames).await
                }
                None => {
                    // The world host let go of this player; the world connection ends too.
                    inbox = None;
                    Ok(())
                }
            },
            _ = ping.tick() => conn.send(&pings.next()).await,
            received = conn.recv() => match received {
                Ok(message) => {
                    if message.type_id == wire::MapdataPing::TYPE_ID {
                        if let Some(round_trip) = pings.echoed() {
                            let ns = u64::try_from(round_trip.as_nanos()).unwrap_or(u64::MAX);
                            shared.counted.map_echoes.fetch_add(1, Ordering::Relaxed);
                            shared.counted.map_round_trip_ns.fetch_add(ns, Ordering::Relaxed);
                            if let Some(tally) = conn.tally() {
                                tally.record("map_rtt_ms", ns / 1_000_000);
                            }
                        }
                    } else {
                        // The client sends nothing else here except `WORLD_XC_RESPONSE`, and
                        // trvd never asks for one.
                        conn.outcome(message.type_id, crate::telemetry::Outcome::Unhandled);
                        trace!(message = %type_name(message.type_id), "ignored on the map-data connection");
                    }
                    Ok(())
                }
                Err(error) => Err(error),
            },
        };
        if let Err(error) = step {
            log_end(&error);
            break;
        }
    }
    conn.log_unparsed();
}

/// The next frame of the map-data outbox; never, without one.
async fn next_frame(inbox: &mut Option<OutboxReader>) -> Option<Vec<RawMessage>> {
    match inbox {
        Some(inbox) => inbox.recv().await,
        None => std::future::pending().await,
    }
}

/// `messages`, the hub entry's map data, as the world host makes it of the entry's columns of
/// `world` for `entity`'s player, waited for however long the world's thread takes (module docs).
pub(super) async fn entry_map_data(
    host: &WorldHandle,
    world: WorldId,
    entity: EntityId,
    messages: Vec<RawMessage>,
) -> Result<Vec<RawMessage>, StoreGone> {
    host.call_world(move |_, host| host.entry_map_data(world, entity, messages))
        .await
}

/// Most frames of the map-data outbox one write takes (ours): a full stream batch and the block
/// changes beside it, without holding the pings up behind a long queue.
const FRAMES_PER_WRITE: usize = 64;

/// Most message bytes the frames of one write share a wire frame up to (ours, well under the
/// official 459 KB frame of 64 columns, OBSERVED, s2b-s7a-login-anatomy.md section 4.1).
const SHARED_FRAME_BYTES: usize = 256 * 1024;

/// `first` and the frames queued behind it in `inbox`, at most [`FRAMES_PER_WRITE`], for one write
/// (module docs), joined into as few wire frames as [`SHARED_FRAME_BYTES`] allows, in order: a
/// batch of streamed columns goes as one frame, as the official server sent 12 to 25 columns a
/// frame (OBSERVED, docs/flows.md section 3, step 5).
fn ready_frames(first: Vec<RawMessage>, inbox: Option<&mut OutboxReader>) -> Vec<Vec<RawMessage>> {
    let bytes = |frame: &[RawMessage]| frame.iter().map(RawMessage::encoded_len).sum::<usize>();
    let mut size = bytes(&first);
    let mut joined = vec![first];
    let Some(inbox) = inbox else {
        return joined;
    };
    for _ in 1..FRAMES_PER_WRITE {
        let Some(frame) = inbox.try_recv() else {
            break;
        };
        let len = bytes(&frame);
        match joined.last_mut() {
            Some(last) if size + len <= SHARED_FRAME_BYTES => {
                last.extend(frame);
                size += len;
            }
            _ => {
                joined.push(frame);
                size = len;
            }
        }
    }
    joined
}

/// Waits for `token`; never, without one.
async fn cancelled(token: Option<&CancellationToken>) {
    match token {
        Some(token) => token.cancelled().await,
        None => std::future::pending().await,
    }
}

/// Most pings whose send times are kept while their echoes are outstanding. Over a path slower
/// than this many ping periods the oldest is forgotten, and its echo is timed against a later one.
const PINGS_OUTSTANDING: usize = 16;

/// The ping state of one map-data connection: when the pings still waiting for their echo went
/// out and what the last echo took.
#[derive(Debug, Default)]
struct Pings {
    /// Send times of the pings not echoed yet, oldest first. The client echoes in order, so
    /// an echo answers the oldest; a round trip longer than the ping period still reads right.
    outstanding: VecDeque<Instant>,
    /// How long the last echo took.
    round_trip: Option<Duration>,
}

impl Pings {
    /// The next ping, carrying the last round trip (none before the first echo).
    fn next(&mut self) -> RawMessage {
        self.sent(Instant::now())
    }

    fn sent(&mut self, at: Instant) -> RawMessage {
        if self.outstanding.len() == PINGS_OUTSTANDING {
            self.outstanding.pop_front();
        }
        self.outstanding.push_back(at);
        protocol::mapdata_ping(self.round_trip)
    }

    /// The client echoed a ping: the round trip of the oldest outstanding one, if any.
    fn echoed(&mut self) -> Option<Duration> {
        self.echoed_at(Instant::now())
    }

    fn echoed_at(&mut self, at: Instant) -> Option<Duration> {
        let sent = self.outstanding.pop_front()?;
        self.round_trip = Some(at.saturating_duration_since(sent));
        self.round_trip
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pings_carry_the_round_trip_of_the_last_echo() {
        let mut pings = Pings::default();
        let first = wire::MapdataPing::from_raw(&pings.next()).unwrap();
        assert_eq!(first.seconds, None, "the first ping is empty");
        // No echo yet: the next ping is empty too.
        let second = wire::MapdataPing::from_raw(&pings.next()).unwrap();
        assert_eq!(second.seconds, None);
        pings.echoed();
        let third = wire::MapdataPing::from_raw(&pings.next()).unwrap();
        assert!(third.seconds.is_some());
        // An echo without a ping out changes nothing.
        pings.echoed();
        pings.echoed();
        assert!(pings.round_trip.is_some());
    }

    #[test]
    fn a_round_trip_longer_than_the_ping_period_is_timed_against_its_own_ping() {
        // A 1.0 s round trip with pings every 0.527 s: two pings are out when the first echo
        // comes back, and each echo answers the oldest.
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut pings = Pings::default();
        pings.sent(at(0));
        pings.sent(at(527));
        pings.echoed_at(at(1000));
        assert_eq!(pings.round_trip, Some(Duration::from_millis(1000)));
        pings.sent(at(1054));
        pings.echoed_at(at(1527));
        assert_eq!(pings.round_trip, Some(Duration::from_millis(1000)));
        // The queue is bounded: a client that never echoes costs nothing.
        for n in 0..100 {
            pings.sent(at(2000 + n));
        }
        assert_eq!(pings.outstanding.len(), PINGS_OUTSTANDING);
    }
}

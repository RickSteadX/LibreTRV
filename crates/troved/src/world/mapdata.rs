//! The map-data connection, the client's third connection of a world login
//! (docs/research/s2b-s7a-login-anatomy.md sections 4 and 5).
//!
//! It opens with `WORLD_POST_LOGIN_ACK {account, nonce, login-finished token}` and no handshake,
//! parsed within the strict pre-authentication limits ([`crate::protocol::PRE_AUTH_LIMITS`]).
//! troved checks the three values against the session (the token and nonce of the world login,
//! single use, compared in constant time) and answers `WORLD_POST_LOGIN_ACK_ACK {0: 1}` at once.
//! The map data of [`super::content::WorldEntryContent::map_data`] (for the hub, its columns in
//! the variant its protection switch puts in force, [`super::columns::HubMap`]) follows
//! [`crate::protocol::MAP_DATA_AFTER_WORLD_DATA`] after the world connection has sent
//! `WORLD_DATA` ([`crate::sessions::WorldGrant::world_data_sent`]). That is the official order:
//! in all three S1 world logins the ack-ack came in the same millisecond as the client's
//! acknowledgement, `WORLD_DATA` 0.1 to 0.2 s later, and the first map batch 1.2 to 1.4 s after
//! that, with the client's `WORLD_READY` behind it (OBSERVED,
//! docs/research/s2b-s7a-login-anatomy.md section 4.1). The connection then lives as long as the
//! player's world connection ([`crate::protocol::MAP_DATA_LIFETIME`], OBSERVED). troved sends no
//! keepalive on it, as the official server sends none; it pings the client with
//! [`crate::protocol::mapdata_ping`] (first after `timeouts.mapdata_first_ping`, then every
//! `timeouts.mapdata_ping`), and the client echoes each ping (OBSERVED,
//! docs/research/s1-capture-results.md section 4.2).

use std::collections::VecDeque;
use std::sync::Arc;

use tokio::time::{Instant, MissedTickBehavior};
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, trace};
use trove_codec::generated::p1_103_455 as wire;
use trove_codec::{Message, RawMessage};
use trove_store::mask_glyph_id;
use zeroize::Zeroize;

use super::host::OutboxReader;
use super::{Instance, log_end};
use crate::protocol::{self, MAP_DATA_AFTER_WORLD_DATA, MAP_DATA_LIFETIME, MapDataLifetime};
use crate::server::Shared;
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
    let result = shared
        .registry
        .mapdata_login(glyph, instance.world.id, nonce, token);
    nonce.zeroize();
    token.zeroize();
    let grant = match result {
        Ok(grant) => grant,
        Err(reason) => {
            info!(
                glyph = %mask_glyph_id(&glyph.to_string()),
                %reason,
                "map-data login refused; closing"
            );
            return;
        }
    };
    conn.logged_in();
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
            debug!("the world connection ended before the map data; closing the map-data connection");
            return;
        }
        () = shared.shutdown.cancelled() => return,
    }
    let entry = instance.entry(&grant.session, grant.entity);
    let mut map_data = shared.content.map_data(&entry);
    // The hub's columns go out in the variant its protection switch puts in force; the world
    // host learns which at the join, through the map-data outbox.
    if let Some(hub_map) = shared
        .hub_map
        .as_ref()
        .filter(|hub_map| hub_map.hub() == instance.world.id)
    {
        let (messages, open) = hub_map.entry_map_data(map_data);
        map_data = messages;
        if let Some(inbox) = &grant.map_inbox {
            inbox.entry_sent(open);
        }
        if open {
            debug!("the hub's protection is off: its entry columns go out opened");
        }
    }
    if let Err(error) = conn.send_all(&map_data).await {
        log_end(&error);
        return;
    }
    debug!(entity = grant.entity, "map data sent");
    if MAP_DATA_LIFETIME == MapDataLifetime::CloseAfterMapData {
        return;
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
                debug!("the world connection ended; closing the map-data connection");
                break;
            }
            () = shared.shutdown.cancelled() => break,
            () = cancelled(fell_behind.as_ref()) => {
                info!("the client fell too far behind on map data; closing its map-data connection");
                break;
            }
            frame = next_frame(&mut inbox) => match frame {
                Some(frame) => conn.send_frame(&frame).await,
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
                        pings.echoed();
                    } else {
                        // The client sends nothing else here except `WORLD_XC_RESPONSE`, and
                        // troved never asks for one.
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
    round_trip: Option<std::time::Duration>,
}

impl Pings {
    /// The next ping, carrying the last round trip (none before the first echo).
    fn next(&mut self) -> RawMessage {
        self.sent(Instant::now())
    }

    /// [`Pings::next`], sent at `at`.
    fn sent(&mut self, at: Instant) -> RawMessage {
        if self.outstanding.len() == PINGS_OUTSTANDING {
            self.outstanding.pop_front();
        }
        self.outstanding.push_back(at);
        protocol::mapdata_ping(self.round_trip)
    }

    /// The client echoed a ping: the round trip of the oldest outstanding one, if any.
    fn echoed(&mut self) {
        self.echoed_at(Instant::now());
    }

    /// [`Pings::echoed`], echoed at `at`.
    fn echoed_at(&mut self, at: Instant) {
        if let Some(sent) = self.outstanding.pop_front() {
            self.round_trip = Some(at.saturating_duration_since(sent));
        }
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
        let at = |ms| start + std::time::Duration::from_millis(ms);
        let mut pings = Pings::default();
        pings.sent(at(0));
        pings.sent(at(527));
        pings.echoed_at(at(1000));
        assert_eq!(
            pings.round_trip,
            Some(std::time::Duration::from_millis(1000))
        );
        pings.sent(at(1054));
        pings.echoed_at(at(1527));
        assert_eq!(
            pings.round_trip,
            Some(std::time::Duration::from_millis(1000))
        );
        // The queue is bounded: a client that never echoes costs nothing.
        for n in 0..100 {
            pings.sent(at(2000 + n));
        }
        assert_eq!(pings.outstanding.len(), PINGS_OUTSTANDING);
    }
}

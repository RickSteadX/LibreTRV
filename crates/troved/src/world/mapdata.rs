//! The map-data connection (P1's third, post-login connection; docs/research/p1-message-layer.md
//! sections 3.3, 4.3 and 4.6).
//!
//! It opens with `WORLD_POST_LOGIN_ACK {account, nonce, login-finished token}` and no handshake,
//! parsed within the strict pre-authentication limits ([`crate::protocol::PRE_AUTH_LIMITS`]).
//! troved checks the three values against the session (the token and nonce of the world login,
//! single use, compared in constant time), answers `WORLD_POST_LOGIN_ACK_ACK` and then the
//! map data of [`super::content::WorldEntryContent::map_data`]. What happens next follows
//! [`crate::protocol::MAP_DATA_LIFETIME`] (PROVISIONAL): by default the connection stays open
//! with keepalives until the player's world connection ends.

use std::sync::Arc;

use tokio::time::{Instant, MissedTickBehavior};
use tracing::{debug, info, trace};
use trove_codec::generated::p1_103_453 as wire;
use trove_codec::{Message, RawMessage};
use trove_store::mask_glyph_id;
use zeroize::Zeroize;

use super::{Instance, log_end};
use crate::protocol::{self, MAP_DATA_LIFETIME, MapDataLifetime};
use crate::server::Shared;
use crate::type_name;

pub(super) async fn serve(
    shared: &Arc<Shared>,
    instance: &Arc<Instance>,
    mut conn: crate::net::Conn,
    first: RawMessage,
) {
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
    let entry = instance.entry(grant.session.account.id.0, grant.entity);
    let mut messages = vec![protocol::post_login_ack_ack()];
    messages.extend(shared.content.map_data(&entry));
    if let Err(error) = conn.send_all(&messages).await {
        log_end(&error);
        return;
    }
    debug!(entity = grant.entity, "map data sent");
    if MAP_DATA_LIFETIME == MapDataLifetime::CloseAfterMapData {
        return;
    }
    let period = shared.timeouts.keepalive;
    let mut keepalive = tokio::time::interval_at(Instant::now() + period, period);
    keepalive.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        let step = tokio::select! {
            () = grant.game.cancelled() => {
                debug!("the world connection ended; closing the map-data connection");
                break;
            }
            () = shared.shutdown.cancelled() => break,
            _ = keepalive.tick() => conn.send(&protocol::keepalive()).await,
            received = conn.recv() => match received {
                Ok(message) => {
                    // P1 sends nothing here except anti-cheat answers, and troved never asks.
                    trace!(message = %type_name(message.type_id), "ignored on the map-data connection");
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
}

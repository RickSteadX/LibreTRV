# Login flows as implemented

This note describes the three connections of a login (AS, world, map data) exactly as troved and trove-client implement them, step by step, and what happens in game. Each step names its source. Nothing here has been seen on the wire with the real client yet. The forms come from prior-art client P1 and from static analysis of the 103-455 exe; spikes S2b and S4 check them against the first capture. Section 6 lists what those spikes must look at, and section 7 what S7b and S7c must find for the features that have no messages yet.

Tests in `crates/troved/tests/e2e.rs` hold the implementation to this note. `login_reaches_in_game` checks the message order of sections 1 to 3 connection by connection, as the client recorded it. `the_wire_framing_matches_docs_flows` checks every frame and its flag as it crossed the wire. `two_clients_see_each_other` and `class_switch_all_classes` check the in-game forms of section 4, and `a_silent_p1_like_client_stays_connected` the idle policy of sections 1 and 4. A change to the flow changes those tests and this note together.

How to read it:

- C is the client (trove-client, or trove-hc on top of it). S is troved.
- msg §N is a section of [research/p1-message-layer.md](research/p1-message-layer.md), frame §N of [research/p1-frame-layer.md](research/p1-frame-layer.md). P1 means what P1's client does according to those notes.
- INFERRED marks a choice made here where the notes say nothing. PROVISIONAL marks a server form that is a placeholder until a capture shows the official one.
- Server choices live in `crates/troved/src/protocol.rs`, which starts with a table of the choices that act on behaviour. Client choices live in `crates/trove-client/src/choices.rs`. Section 6 names the function to change for each item.
- The game side of every world (positions, classes, protected areas, block edits, cornerstones) is `crates/trove-world`, which troved runs together with the store on one thread (its world host). trove-world's own guesses, such as the hub's spawn point and the interest radius, are in its `provisional` module.
- Fields are written `{number: value}`. Integers travel by P1's value rule: 0 as wire 0, 1 as wire 1, negative as zigzag, the rest as a varint (msg §1.5).

Observed in S1 (session `20261019T153155Z_s1`, captured on 2026-10-19; [research/s1-capture-results.md](research/s1-capture-results.md)): the steps below are still what troved and trove-client do, and each section now ends with a note on what the official client and server did in that session. Two conventions differ already:

- The official encoders never write wire 0. A zero integer is left out, 1 is wire 1, a negative value zigzag and the rest a varint ([research/s1-gameplay-messages.md](research/s1-gameplay-messages.md) section 8.3).
- Wire 5 carries 8 bytes (an f64), wire 23 an embedded typed message and wire 31 a list. trove-codec reads none of the three correctly yet (same section).

Frames of client messages (P1's three builders, msg §4.4 and frame §2):

| Name | Frames on the wire |
|---|---|
| plain | one flag-0 frame holding the message |
| login pair | a 16-byte flag-0 frame holding only padding, then the message deflated in a flag-1 frame |
| raw pair | a 16-byte flag-1 frame holding only padding, then the message in a flag-0 frame |
| empty | one 16-byte flag-0 frame holding only padding |

trove-client deflates with zlib level 1, so its stream starts `78 01` as P1's does (frame §4). troved sends every message in a flag-0 frame of its own (PROVISIONAL, frame §8; S2b item 9 counts the real flags and messages per frame).

Observed in S1 ([research/s2b-s7a-login-anatomy.md](research/s2b-s7a-login-anatomy.md) section 8):

- The real client uses exactly these builders: login pairs for its five logins, raw pairs for the follow-up and the first `WORLD_XC_RESPONSE` of each world connection, plain frames for everything else. It sends no empty frame before `WORLD_LOGIN`.
- Both sides deflate at level 1 (`78 01`) and sync-flush every chunk.
- The official AS sends only flag-0 frames, batching messages queued together.
- World and map data send flag-1 frames holding many messages each, except `WORLD_MAP_DATA` and `WORLD_PLAYER_FULL_DATA`, which travel in flag-0 frames. A 16-byte flag-0 lead usually precedes the next flag-1 frame.

## 1. AS connection

1. C connects to the AS. trove-client first passes the address through its destination guard, which allows only loopback, RFC 1918, CGNAT, `::1` and `fc00::/7` addresses. S checks the source address against `access.allowed_cidrs` (an IPv4-mapped address counts as IPv4) and the per-address connection cap before it reads a byte, and sets `SO_KEEPALIVE` and `TCP_USER_TIMEOUT` on the socket (step 11). The handshake and login must finish within `timeouts.login` (30 s by default), and until then a frame above `limits.max_login_frame` (256 KiB) closes the connection unread. Until the login, S also parses within trove-codec's strict pre-authentication limits: 64 fields per message, nested ones included, 4 levels of nesting and 16 messages per frame (`protocol::PRE_AUTH_LIMITS`). After it, the limits are 1024 fields, 8 levels and 64 messages (`protocol::IN_GAME_LIMITS`). A message over them counts as an anomaly. The world and map-data connections follow the same rules. Source: docs/03 §2.6 for the address check; the cap, the frame limits and the parse limits are troved's and trove-codec's own (INFERRED).
2. C sends `AUTH_HANDSHAKE {0: version, 1: "1", 2: 1}`, plain. The version is the build profile's `version_check.value`, `STABLE-103-455` for this build (H11, still inferred in the profile). Source: msg §3.1, §4.4.
3. S compares the version with the profile's, ignoring case and surrounding white space, and answers `AUTH_HANDSHAKE_ACK {0: 1}` with field 0 as wire 1. On a mismatch it sends the ack without field 0 and closes; C reports a version rejection. Source: msg §3.1, P1 accepts any field 0 and gives up without one. The value 1 is PROVISIONAL. msg §4.8 advises accepting and logging any version until S2b; troved refuses a mismatch instead, as its implementation brief required (`protocol::version_matches`).
4. C sends `AUTH_LOGIN {0: ticket XML, 1: signature, 2: account id, 4: 1}` as a login pair, with field 2 always a wire-3 varint. The ticket is minted locally by `trove_codec::mint_local_ticket` and the signature is a placeholder. Source: msg §3.1, §4.4.
5. S reads the `accountId` of the ticket and requires it to equal field 2. It does not check the signature, which nothing on our side can verify (research/glyph-ticket-and-handoff.md §3). It refuses the login, closing the connection without a reply, when:
   - another login of the account is being checked or waits for its world login;
   - the account is unknown (it goes on the pending list for `trovectl account pending`);
   - the account is denied;
   - its import state is `never` or `armed`, which needs the import relay this build lacks (`trovectl import skip` lets a test account in).

   C reports a refused login when the AS closes after `AUTH_LOGIN` without assigning a world. Source: PROVISIONAL on troved's side, INFERRED on the client's (P1 just moves to the next AS host, msg §4.1).
6. S sends `AUTH_RESP1 {0: token}`. The token is random in 1 to 2^63 - 1 and comes back in `WORLD_LOGIN`. Source: msg §3.1 (P1 keeps field 0 as an i64); the range is INFERRED from that.
7. S sends `AUTH_RESP2 {1: token2}`, token2 being a random varint of exactly 9 bytes (2^56 or more). The 10 bytes after the message header are then one whole field, the tag `0b` plus the varint, which is what P1 copies into its follow-up. Source: msg §3.1 for P1's copy; the layout is INFERRED (S2b item 4).
8. S sends the world assignment, `NET_NM {1: {0: "<address>:<port>", 1: "$Channel_World#<channel>"}, 2: 0x005BE008}`. The inner type is `NM_RECV_LOGIN`. The address is `world.public_world_address` (an IPv6 literal goes in brackets), the port is the one the hub instance bound, and the channel is the hub's local world id. Steps 6 to 8 leave in one write, one message per frame. Source: msg §4.5 for the address string and the channel literal; the message, inner type, field numbers and brackets are PROVISIONAL (S2b item 7).
9. C sends the login follow-up right after the second message that follows `AUTH_LOGIN`, provided `AUTH_RESP2` was one of the two: `AUTH_SESSION_DATA {1: {0: account id, <the 10 bytes after AUTH_RESP2's header>, 4: 1}, 2: 0x0B2BFF4C}` as a raw pair. The inner type is `SD_LOGIN_FOLLOWUP`. C takes the 10 bytes from the message itself, where P1 takes them from the frame. It also writes the real inner length, where P1 always writes 17. Both give P1's bytes when P1's assumptions hold. S accepts the message and does nothing with it. Source: msg §3.1, §1.8, §4.4.
10. C finds the world address and channel in `NET_NM`. It walks the fields of each `NET_NM` that arrives after `AUTH_LOGIN`, nested sequences included, for a `host:port` string and for `$Channel_World#` followed by digits. The `AUTH_RESP1` token it will present is the one it held when the address arrived. Source: msg §4.5 for the token rule; the field walk is INFERRED (`choices::scan_nm`), since P1 scans the whole frame for `.triongames.com` or `.trovegame.com` names and would not find an IP literal.
11. The AS connection stays open for the life of the session. S sends `NET_KEEPALIVE {}` every `timeouts.keepalive` (20 s). It does not close the connection when the client says nothing: `timeouts.idle` is 0 by default, and only a configured value closes a connection after that long without client data. A peer that vanished is found by the transport instead. Data S wrote that stays unacknowledged for `timeouts.dead_peer` (60 s) ends the connection (`TCP_USER_TIMEOUT`), and `SO_KEEPALIVE` probes start after half that time without traffic (at most 32767 s, the kernel's limit, for a `dead_peer` above 18 hours). If no world login arrives within `timeouts.world_login` (60 s), S ends the session and closes the connection. C ignores keepalives until it is in game and echoes each one afterwards. Source: P1 never sends a keepalive and ignores the server's (msg §4.9). It treats 60 s without data as a lost connection and ends its run when the AS socket closes (msg §4.1, §4.11 item 5). It stays connected to the official servers all the same, so they tolerate a silent client, and troved does too (INFERRED). The echo is trove-client's choice (S2b item 10).

Observed in S1 ([research/s2b-s7a-login-anatomy.md](research/s2b-s7a-login-anatomy.md) sections 1 to 3):

- Steps 2 and 3: the handshake and its ack `{0: 1}` (wire 1) are byte for byte what troved and trove-client send, with `STABLE-103-455` in upper case (H11). No refusal was seen.
- Step 4: `AUTH_LOGIN` also carries a field 3, a client constant that comes back as follow-up field 2 and `WORLD_LOGIN` field 4. The signature is 64 characters.
- Steps 6 to 8 do not leave in one write. The official AS sends `AUTH_RESP1` and `AUTH_RESP2 {1, 2}` (two fields), waits for the follow-up, and then sends about 13 `NET_NM`, each with a field 0.
- Step 8: the world assignment is the inner type `NM_WORLD_INFO` (0x0AB913FB), `{1: "<host name>:<port>", 2: world id, 3: "*", 4: world kind (10 hub, 12 adventure), 6: -1, 7: 32}`. The host was a `trovegame.com` name, never an IP literal. The world and say chat channels are joined in separate NM 0x0EC85F8C messages. `NM_RECV_LOGIN` carries only `{2: "trove-pc-live-us"}`.
- Step 9: the follow-up is `{0: account id, 1: AUTH_RESP2 field 1, 2: the client constant, 4: 1}`, a raw pair 6 to 31 ms after `AUTH_RESP2`. It is re-encoded, not 10 copied bytes.
- Step 10: the "channel" is the world id, which is negative (`$Channel_World#-81498`), so a digits-only scan misses it.
- Step 11: the official AS sends `NET_KEEPALIVE` every 2.0 s, and on the AS only. The client never echoes it; it answers each with a clock ping, 0x0E0CB65E `{0: f64}`, which the server answers in turn. troved's codec cannot parse 71% of those pings, and troved would count them as anomalies and close the AS. The AS stays open for the whole session, and the client closes it after its logout notice 0x0DFA778D.

## 2. World connection

1. C connects to the assigned address, which passes the destination guard first (a host name is resolved once and every address it resolves to must pass). S applies the address checks of section 1 and routes the connection by its first message: `WORLD_HANDSHAKE` starts a game connection, `WORLD_POST_LOGIN_ACK` a map-data connection (section 3), anything else is closed. Source: INFERRED from msg §4.6, since P1 opens map data to the world socket's own address and port.
2. C sends `WORLD_HANDSHAKE {0: version, 1: "1", 2: account id, 3: email, 4: 1}`, plain. The email is a placeholder under `example.invalid`. S reads the version and the account id and wipes the frame. Source: msg §3.2.
3. S checks the version only and answers `WORLD_HANDSHAKE_ACK {0: 1}`. On a mismatch it sends the ack without field 0 and closes, and C reports a version rejection. Whether a login waits for this account is left to step 7. Source: msg §3.2 for the ack. Checking the session at step 7 is INFERRED: P1 treats the world connect as its `VersionCheck` step (msg §4.10), and `00 00` in step 7 is the login failure it knows.
4. C sends `WORLD_HANDSHAKE_DONE {}`, plain. Source: msg §3.2.
5. S sends `WORLD_PRE_CHALLENGE {}`. Source: msg §3.2, P1 sends its login only after this message; its real fields are S7a item 2.
6. C answers with an empty frame, then sends `WORLD_LOGIN {0: account id, 1: AUTH_RESP1 token, 2: 1, 5: nonce, 6: signature, 7: ticket XML}` as a login pair. The nonce is a random 32-bit value read as an i32, so a negative one travels as zigzag. Source: msg §3.2, §4.4.
7. S checks that the account equals the handshake's and that a session of this account waits for its world login in this world. The token must be that session's unused `AUTH_RESP1` token, compared in constant time. It does not read the ticket or the signature. It answers `WORLD_LOGIN_FINISHED {1: token}` with no field 0; the new token is random like the first and serves the map-data connection. A failed check gets `WORLD_LOGIN_FINISHED {0: 00 00, 1: 0}` and the connection is closed; C reports a refused login. S never sends `WORLD_XC_CHALLENGE`, and C ends the session if one arrives on any connection. Source: msg §3.2 (no status is success for P1, `00 00` is failure); the success form is PROVISIONAL (S7a item 4); docs/03 §2.5 for never challenging.
8. C opens the map-data connection (section 3).
9. When `WORLD_POST_LOGIN_ACK_ACK` arrives on map data, C sends `WORLD_CHANNEL_JOIN {0: channel}` and `WORLD_CHANNEL_JOIN2 {0: 210}`, both plain. S logs a join naming another channel and enters the player in the assigned world anyway. Source: msg §3.2.
10. At the first channel join S sends `WORLD_DATA {}`. Source: P1's order in msg §4.2, INFERRED (S7a item 7 records the real one); the empty content is PROVISIONAL (S4).
11. C sends `WORLD_READY {}` once, when `WORLD_MAP_DATA` arrives on map data or 1.5 s after the first `WORLD_DATA`, whichever comes first. With troved the map data arrives before `WORLD_DATA`, so `WORLD_READY` follows the joins at once. Source: msg §3.2, §3.3.
12. At `WORLD_READY` S puts the player into trove-world's instance of the world. It sends `WORLD_DATA` if it has not gone out yet, then `WORLD_LOCAL_PLAYER_LOADED {0: entity id}` with a non-zero wire-3 id, unique across worlds (one counter for the whole process, handed out at the world login). Then, for every player already in the world, it sends `WORLD_SPAWN_ENTITY {0: entity id, 2: "Player", 3: x, 4: y, 5: z}` followed by that player's class (section 4), and each of them gets the same two messages about the newcomer. The coordinates are the block a player stands in, as integers. The newcomer appears on the world's spawn block: 0, 32, 0 in the hub, the block above trove-world's flat ground, whose top layer is y 31. A player already present is shown where it last moved. Source: msg §3.2 for `WORLD_LOCAL_PLAYER_LOADED` and for the spawn's fields 2 to 5 (P1's comment); the entity id in field 0 is INFERRED, the spawn point PROVISIONAL (trove-world's flat hub) and the class after the spawn INFERRED.
13. C is in game once `WORLD_READY` went out and `WORLD_LOCAL_PLAYER_LOADED` named its entity. It drops `WORLD_LOCAL_PLAYER_LOADED` and entity messages that arrive before the first `WORLD_DATA`, as P1 does; troved's order never makes it drop one. Source: msg §3.2 for the drop rule; needing the entity id is INFERRED (P1 calls itself loaded at `WORLD_READY`).

Observed in S1 ([research/s2b-s7a-login-anatomy.md](research/s2b-s7a-login-anatomy.md) sections 4 to 7):

- Steps 2 to 4 match, and the ack `{0: 1}` is the official form.
- Step 5: `WORLD_PRE_CHALLENGE` carries a constant 20-byte field 0.
- Step 6: the client answers with the login pair only, with no empty frame first. `WORLD_LOGIN` also carries field 4, the client constant.
- Step 7: the success form `{1: token}` is the official one. The official server sends a `WORLD_XC_CHALLENGE` about 0.12 s after `WORLD_LOGIN`, before `WORLD_LOGIN_FINISHED`, and does not wait for the answer. After a world change the client presents the same `AUTH_RESP1` token again.
- Step 9: `WORLD_CHANNEL_JOIN` carries the negative world id as zigzag, and `WORLD_CHANNEL_JOIN2` carries 192, not 210.
- Steps 10 to 12: the official order adds a lot.
  - Before `WORLD_READY`: `WORLD_DATA {0: world id, 1: a world descriptor}`, a burst of about 345 `WORLD_SPAWN_ENTITY` (world entities only) and 64 map columns.
  - After it: 16 `WORLD_LOCALIZED_NOTICE`, 26 to 28 service entities (0x08A6C239), and `WORLD_LOCAL_PLAYER_LOADED {0: id, 2: the own entity, about 500 KB}`.
  - Then one `WORLD_PLAYER_FULL_DATA` per other player present. Players never arrive as a `"Player"` spawn.
- Step 11: `WORLD_READY` followed the first map batch by 7 to 755 ms, 1.2 to 2.0 s after `WORLD_DATA`.
- Step 12: the hub spawn is near (63.5, 85, 64.5), not 0, 32, 0.

## 3. Map-data connection

1. C connects to the world connection's peer IP and port. Source: msg §3.2, §4.6.
2. C sends `WORLD_POST_LOGIN_ACK {0: account id, 1: nonce, 2: login-finished token}`, plain, with no handshake before it. Source: msg §3.3.
3. S parses the message within the pre-authentication limits of section 1, step 1. It checks the three values against the world login: the account, the nonce of `WORLD_LOGIN` and the token of `WORLD_LOGIN_FINISHED`. Nonce and token are compared in constant time, and the token is good for one use. It also dies with the world connection that issued it. S answers `WORLD_POST_LOGIN_ACK_ACK {}` and then the map data, `WORLD_MAP_DATA {}`. On a failed check S closes without a reply, and C reports the connection closed during the map-data stage, as P1 exits when map data ends before the acknowledgement. Source: msg §3.3; the empty content is PROVISIONAL (S4).
4. S keeps the connection open with keepalives and no idle limit, and closes it when the player's world connection ends. C treats an end of map data after the acknowledgement as a note during the login and as an event in game, never as an error. Source: PROVISIONAL (S7a item 5, `protocol::MAP_DATA_LIFETIME`); P1's readme calls the connection short-lived (msg §4.3).

Observed in S1 ([research/s2b-s7a-login-anatomy.md](research/s2b-s7a-login-anatomy.md) sections 4 and 5):

- Steps 1 and 2 match. The client opened map data 3 to 26 ms after `WORLD_LOGIN_FINISHED`, to the world connection's IP and port.
- Step 3: the official `WORLD_POST_LOGIN_ACK_ACK` is `{0: 1}` (wire 1). It is followed by 0x0688C5F2 once and then `WORLD_MAP_DATA` in batches of 64 columns, `{0: x, 1: z, 2: zlib column}`.
- Step 4: the lifetime is confirmed. Map data lives exactly as long as its world connection: the server closed it 65 ms before the world connection at a world change.
- There is no keepalive on map data. The server pings with 0x0D5E6671 (the schema's `WORLD_POSITION_UPDATE`) every 0.527 s, and the client echoes each ping byte for byte. It sends nothing else.

## 4. In game

- World host: everything about the world goes through troved's world host, trove-world's registry and the store on one thread. A game connection awaits the host's answer to the entry and to a class switch. It posts movement without waiting, at most 32 ticks per player in flight, and drops and counts the rest. What the world tells a player arrives through its outbox of 512 messages and 64 KiB, which drops movement when full. A spawn or a class change that does not fit closes that player's world connection, and the player can reconnect with a fresh view. One slow client therefore never stalls the others. Source: troved's own design.
- Keepalives: S sends `NET_KEEPALIVE {}` every 20 s on all three connections. C echoes each one, same type and fields, on the connection it came on, but only while the caller polls the session (there is no background task). S drops no connection for client silence unless `timeouts.idle` is set; it then counts client data on the AS and world connections (map data has none). Source: INFERRED (msg §4.9; S2b item 10).
- Movement: C sends `WORLD_POSITION_UPDATE {0: own entity id, 1: position}` and `WORLD_ROTATION_UPDATE {0: own entity id, 1: rotation, 2: velocity}`, velocity optional, each vector as 12 bytes (three little-endian f32; the rotation as pitch, yaw and roll in radians). S reads that layout (`protocol::movement_position`, `movement_rotation`) and hands the position, yaw and pitch to trove-world. trove-world refuses a position more than 64 blocks outside the world's bounds and names the players within 128 blocks of the mover. They get `WORLD_ENTITY_POSITION {0: mover's entity id, 1: the mover's fields as a nested sequence}`, or `WORLD_ROTATION_UPDATE` in the same shape. A player who comes into range of another gets that player's last position and rotation in the same forms. A tick in any other layout goes unread to every other player of the world, in the same forms, so whatever the real client sends is still relayed. A movement message whose fields take more than 64 bytes is dropped and counted (`protocol::MAX_RELAYED_MOVEMENT`). C reads both its own layout and the relayed one. Source: INFERRED on the client (no layout is known, msg §5; the vector encoding is NetEvent kind 7, msg §1.11), PROVISIONAL on troved; the bounds and the interest radius are trove-world's choices.
- Classes: `WORLD_NET_EVENT {0: actor, 1: params, 2: name, 4: constant}` named `SetClass` switches the player's class. C sends it as P1 does, params `(int class, uint 0)` and field 4 = 10, with its own entity as the actor (trove-client `Session::switch_class`, `trove-hc class`). S takes the first parameter, which must be an integer, as the class number and maps it through its class table (`ClassNumbering`). INFERRED until S7c: the number is the position in the class table sorted by file stem, 0 for `adventurer` to 19 for `tombraiser` on build 103-455. trove-world stores the class in `profile_meta.active_class_id`. A number outside the table is refused: nothing changes, nothing is sent, and the log says so. The other players of the world get `WORLD_NET_EVENT {0: the switching player's entity id as a wire-3 varint, 1: (int class, uint 0), 2: "SetClass", 4: 10}`, and the switching player gets nothing back. The same event follows every spawn, so a newcomer learns the classes of those present and they learn its class; a fresh account has class 0. C reports it as `Event::ClassChanged`. Source: msg §3.2 and §1.11 for the client's event; the table and the way the others are told are INFERRED, since no source shows how the official server tells other clients.
- Other net events: S logs the name (once per name at info level, then at debug) and ignores the event. An event that is not in P1's form, such as one without a parameter blob or with parameters that do not read, is treated the same way and never closes the connection. Parameters are never logged, since they can hold player names.
- `AUTH_SESSION_DATA` asking for a world change (`SD_JOIN_WORLD`, `SD_ATLAS_JOIN`): S logs that world changes are not implemented (S7c). A later `NET_NM` naming another address is reported by C as an event and not followed.
- Block edits, cornerstones and world changes: trove-world handles them (protected areas, palette checks, cornerstone ownership, persistence), and troved reaches them through `troved::WorldOps` without a wire message. Section 7 lists what S7b and S7c must find.
- Leaving: trove-world removes the player and would tell the others, but the schema has no despawn message, so they keep seeing a player who left until they log in again.
- Own position: S sends no spawn of a player to itself and no `WORLD_PLAYER_FULL_DATA`, so C never learns where it stands. `trove-hc walk` therefore walks around the origin at height 0, inside the hub's bounds, while the others were told 0, 32, 0.

Observed in S1 ([research/s1-gameplay-messages.md](research/s1-gameplay-messages.md), [research/s1-capture-results.md](research/s1-capture-results.md) section 4):

- Keepalives: the official server sends `NET_KEEPALIVE` on the AS only, every 2.0 s, and none on world or map data. Liveness on the world connection comes from the client's 5 Hz net events: `Ping`, answered by a server `Ping` and then the client's `FinishPing`, and `MovementUpdate`, answered by `Confirm`. Map data has its own ping. Outside the logins and the world change, the real client was never silent on any connection for more than about 2.6 s.
- Movement: the real client never sends `WORLD_POSITION_UPDATE` or `WORLD_ROTATION_UPDATE` on a world connection; they are a map-data ping and an AS clock ping.
  - It moves with the net event `MovementUpdate` (field 4 = 28; position, velocity, an f64 time, an f32 interval) every 0.205 s, moving or not, together with `SetInput`.
  - Others see movement as `WORLD_ENTITY_UPDATE` component 0x2E (position, velocity, quaternion) plus `SetVelocity` and `SetRotationLocal` events. The latter use parameter kind 9, a quaternion.
  - Players replicate at any distance, other entities within about 90 blocks.
  - `MovementUpdate`'s fields take 65 bytes, above `MAX_RELAYED_MOVEMENT`.
- Classes: `SetClass` is sent as described. The numbers are not table positions: 6 icemage, 7 shadowhunter, 9 adventurer, 11 lunarlancer, 0 knight. The server answers the switcher with `PlayInitSound`, `OnClassChangeComplete` and `OnSubclassChangeComplete` and an update of its entity. Other players learn of it only through that entity update; no `SetClass` ever travels to a client.
- World change: the client sends `SD_ATLAS_JOIN` on the AS. The server closes world and map data and sends a new `NM_WORLD_INFO` on the AS, and the client logs in to the new world ([research/s2b-s7a-login-anatomy.md](research/s2b-s7a-login-anatomy.md) section 6).
- Leaving: other players leave by 0x0AA401B5 `{0: entity id}`. Other entities leave by `WORLD_ENTITY_POSITION`, which carries their 16-block cell, not a position.
- Own position: the official server does not send it in a spawn either. The client takes it from `WORLD_LOCAL_PLAYER_LOADED` field 2 (component 0x2E).

## 5. Sessions and refusals

A session starts when the AS accepts a login and lives in memory only. Until the world login the AS connection owns it: closing that connection, or no world login within `timeouts.world_login`, ends it. After the world login any open connection of the session keeps it alive. A new AS login of the same account replaces the session as soon as the AS accepts it, and the replaced session's connections close. `trovectl account deny` and shutdown end sessions the same way. Source: INFERRED from msg §4.1 (P1 keeps the AS connection for the whole session and stops when it closes); docs/05 §4 for one session per account.

| Case | troved | trove-client reports |
|---|---|---|
| Source address not allowed, or too many connections from it | closes before reading | the connection closed (or an i/o error) |
| Handshake version differs from the profile's (AS or world) | ack without field 0, then closes | version rejected on that connection |
| Unknown, denied or not-imported account, a login of it in progress, a ticket that does not parse or names another account | closes the AS connection without a reply | login refused on the AS connection |
| World login: no session waiting for this world, another account than the handshake's, a wrong or used token | `WORLD_LOGIN_FINISHED {0: 00 00, 1: 0}`, then closes | login refused on the world connection |
| Map data: wrong account, nonce or token, a used token, or the world connection gone | closes without a reply | the map-data connection closed |
| Login not done within `timeouts.login`, no world login within `timeouts.world_login` | closes | a stage timeout or the connection closed |
| In game, nothing from the client for `timeouts.idle`, when it is set (by default it is 0, off) | closes the AS or world connection | an event: disconnected, session ended |
| A peer whose TCP stack acknowledges nothing S sent for `timeouts.dead_peer` (60 s) | the kernel ends the connection (`TCP_USER_TIMEOUT`) | an event: disconnected, or an i/o error |
| In game, a client that takes no data for the send timeout (`timeouts.idle`, 60 s when it is 0) | closes the connection | an event: disconnected |
| A spawn or a class change does not fit the player's full outbox | closes its world connection | an event: disconnected, session ended |
| `SetClass` names a number outside the class table | changes nothing, sends nothing, logs it | nothing |
| Before the login, a message over the pre-authentication parse limits (64 fields, 4 levels, 16 messages per frame) | counts it as an anomaly; past `limits.max_anomalies` it closes | the connection closed |
| A server message whose body holds more than `limits.max_fields_per_message` fields (2^20), or a frame with more than `limits.max_messages_per_frame` messages (4096) | never sends one | a limit error on that connection, found before the fields are allocated |

Observed in S1 ([research/s2b-s7a-login-anatomy.md](research/s2b-s7a-login-anatomy.md) sections 3.4 and 7):

- No refusal of any kind was seen.
- The client ends a session on the AS with 0x0DFA778D (`{0: 2}` at a logoff, `{0: 1}` at the game exit). Within 0.3 s it then resets the world connection and closes map data and the AS. The server never closed an AS connection.
- At most one AS connection was open at a time, and the relogin went to another AS host.
- In game the real client sends messages trove-codec cannot parse (its AS pings). troved counts them as anomalies like the pre-login ones, which would close the AS (the anomaly row above), until the codec reads wire 5.

## 6. What S2b and S4 must check against the first capture

S2b reads the AS login and the world assignment (docs/08 §7, msg §6):

1. The version string in both handshakes. We send and expect `STABLE-103-455` from the profile, and troved refuses anything else. Change the profile's `version_check`, and `protocol::version_matches` if the comparison itself is wrong.
2. `AUTH_HANDSHAKE_ACK`: troved accepts with `{0: 1}` (wire 1) and refuses with no field 0. Check the official field list, and whether a rejection is a missing field 0 or `AUTH_VERSION_ERROR`. Change `protocol::auth_handshake_accepted` and `_rejected`; on the client `choices::handshake_accepted` and `choices::is_version_rejection`.
3. `AUTH_LOGIN`: only fields 0, 1, 2 and 4, the signature length, the zlib header (trove-client writes `78 01`), the empty flag-0 lead, and the real size against troved's 256 KiB pre-login limit. Check every login message against the pre-authentication parse limits too: 64 fields per message, nested ones included, 4 levels and 16 messages per frame. Change `choices::framing` and `choices::DEFLATE_LEVEL`; `protocol::DEFAULT_MAX_LOGIN_FRAME` and `protocol::PRE_AUTH_LIMITS`.
4. The size of the `AUTH_RESP1` token, the layout of `AUTH_RESP2`, and which 10 bytes the client echoes. troved sends `{1: <9-byte varint>}`. Change `protocol::auth_resp1`, `protocol::auth_resp2` and `RESP2_TOKEN_MIN`; `choices::resp1_token` and `choices::resp2_echo`.
5. Whether the real client sends the login follow-up, when, and with which frame flags. trove-client sends it after the second message following the login, as a raw pair with a flag-1 lead. Change `choices::FOLLOWUP_AFTER_MESSAGES` and `choices::framing`.
6. What follows the login and in which order. troved sends `AUTH_RESP1`, `AUTH_RESP2` and `NET_NM` back to back and never `AUTH_QUEUE` or `AUTH_USER_ACK_REQ`. Change `login` in `crates/troved/src/auth.rs`.
7. The world assignment. Check its message and inner type (we use `NET_NM` with `NM_RECV_LOGIN`) and the fields that carry the address and the channel. Check a literal IP against a host name, IPv6 brackets, the port encoding, and any token sent along. P1 only recognises `.triongames.com` and `.trovegame.com` names; if the real client does the same, `world.public_world_address` must be a name the hosts block points at troved. Change `protocol::world_assignment` and `choices::scan_nm`.
8. Which `NET_NM` inner ids appear, and whether more than one `NET_NM` comes during a login. troved sends exactly one.
9. Which server messages travel in flag-1 frames, and how many messages one frame holds. troved uses one flag-0 frame per message. Change `Conn::send` and `Conn::send_all` in `crates/troved/src/net.rs`.
10. Keepalive cadence on each connection, in both directions. troved sends one every 20 s and, by default, drops no connection for client silence; it finds dead peers through `TCP_USER_TIMEOUT` and `SO_KEEPALIVE` after `timeouts.dead_peer` (60 s). trove-client echoes in game. If the real client sends keepalives of its own, a silence limit is still there to use (`timeouts.idle`). Change `timeouts` in the config, and `choices::KeepalivePolicy`.
11. How the official AS refuses a login. troved closes without a reply. Change `Refusal` handling in `crates/troved/src/auth.rs`, and `choices::AS_CLOSE_BEFORE_ASSIGNMENT_IS_REFUSAL` on the client.
12. The largest server messages in the capture, such as `WORLD_DATA`, `WORLD_MAP_DATA` and `WORLD_PLAYER_FULL_DATA`: how many fields each holds, nested ones included, and how deep they nest. trove-client parses up to 2^20 fields per message, 8 nested levels and 4096 messages per frame. These numbers are INFERRED, sized to the 32 MiB a frame may inflate to. A message whose body is above the field limit ends the session. A nested sequence beyond the limits is left unparsed: a `NET_NM` is then read as bytes, and relayed movement arrives as a plain message event. Change `choices::MAX_FIELDS_PER_MESSAGE` and `choices::MAX_NESTING_DEPTH`, or `Limits` for one session. Check the largest client messages as well: troved parses them within 1024 fields, 8 levels and 64 messages per frame once a connection has logged in (`protocol::IN_GAME_LIMITS`, INFERRED).

S4 runs the real client against troved, which never challenges it (docs/08 §7, docs/03 §2.5):

1. Whether the client reaches "Entering World" without any `WORLD_XC_CHALLENGE`, and if not, which `$LoadingStatus` step it stalls at (msg §4.10).
2. The world handshake: troved checks only the version and answers `{0: 1}`, then an empty `WORLD_PRE_CHALLENGE`. Check that the client answers with an empty frame and then `WORLD_LOGIN` (S7a items 1 to 3), and how it shows a refused version.
3. `WORLD_LOGIN_FINISHED`: troved sends `{1: token}` without a status, and `{0: 00 00, 1: 0}` to refuse. Check what the client shows for each (S7a item 4). Change `protocol::world_login_finished` and `world_login_refused`.
4. The map-data connection on the world port, recognised by its first message; the empty `WORLD_POST_LOGIN_ACK_ACK` and `WORLD_MAP_DATA`; troved keeping the connection open. Check who closes it and when (S7a item 5). Change `protocol::MAP_DATA_LIFETIME` and the entry content.
5. The entry order: troved sends `WORLD_DATA` at the first channel join and `WORLD_LOCAL_PLAYER_LOADED` after `WORLD_READY` (S7a item 7). Change `crates/troved/src/world/game.rs`.
6. Whether empty `WORLD_DATA` and `WORLD_MAP_DATA`, and no `WORLD_PLAYER_FULL_DATA`, are enough to leave the loading screen. If they are not, captured content plugs in as a `WorldEntryContent` through `ServerBuilder::entry_content`.
7. The channel: troved hands out the world's local id after `$Channel_World#`; check that the client sends it back unchanged in `WORLD_CHANNEL_JOIN`.
8. Where the client learns its own position, since troved sends neither a spawn of the player to itself nor `WORLD_PLAYER_FULL_DATA`.
9. The spawn and movement forms of section 4 (field 0 for the entity id, integer coordinates, the nested relay) and what the client sends when it moves. These matter once two real clients meet (S7a). troved reads only trove-client's layout into trove-world and relays anything else unread. Change `protocol::spawn_player`, `relay_position`, `relay_rotation`, `movement_position` and `movement_rotation`; `choices::position_update`, `rotation_update` and the parsers next to them.
10. Whether the client keeps its AS connection open for the whole session. troved ends a session whose AS connection closes before the world login, and keeps an in-world session alive while any of its connections is open.
11. Silence and dead peers over a real session. troved drops no silent client, so the client should stay connected through a quiet minute in the hub. Killing the game is not a dead peer: its system closes the sockets, and troved's side ends at once. A dead peer is a client that vanishes without closing, such as the friend's machine losing its network link or going to sleep in game; troved's side should then end within about `timeouts.keepalive` plus `timeouts.dead_peer` (80 s by default), and troved's log shows the session end.
12. Movement messages over 64 bytes. troved counts the ones it dropped and logs the count when the connection ends ("movement messages were dropped on this connection"). A non-zero count means `protocol::MAX_RELAYED_MOVEMENT` is too small for the real ticks.
13. The net events the real client sends in game. troved logs each new name once at info level ("net event not handled"), which lists the client's vocabulary. Switching class in the game's UI should send `SetClass`: note the number it carries for each class (S7c settles the table, item 8 of section 7).
14. What the client does with troved's `SetClass` event about another player, sent after every spawn and at every switch (S7a, once two real clients meet).

Observed in S1, item by item ([research/s2b-s7a-login-anatomy.md](research/s2b-s7a-login-anatomy.md), [research/s1-gameplay-messages.md](research/s1-gameplay-messages.md)).

S2b:

1. `STABLE-103-455` in all five handshakes.
2. The ack `{0: 1}` is official. No rejection was seen. `AUTH_VERSION_ERROR` is the client's logout notice, not a rejection.
3. Fields 0 to 4 (field 3 is new), a 64-character signature, `78 01`, a flag-0 lead. The real login's size is unknown, because the golden holds a placeholder ticket.
4. `AUTH_RESP1` is a 6- to 10-byte varint. `AUTH_RESP2` is `{1, 2}`. The client re-encodes field 1 into the follow-up.
5. Yes: a raw pair 6 to 31 ms after `AUTH_RESP2`, before any `NET_NM`.
6. The order is in [research/s2b-s7a-login-anatomy.md](research/s2b-s7a-login-anatomy.md) section 1.1. `AUTH_QUEUE` and `AUTH_USER_ACK_REQ` occur only as `NET_NM` inners.
7. `NM_WORLD_INFO` with a host name and port.
8. 13 distinct inner ids; 13 and 48 `NET_NM` on the two AS connections.
9. AS flag 0 and batched; world and map data flag 1 and batched.
10. AS 2.0 s, server to client, answered by the client's ping; none on world or map data.
11. Open.
12. The largest server body was 459,024 bytes. A spawn frame inflates to more than 1 MB, and `WORLD_LOCAL_PLAYER_LOADED` field 2 holds about 130 components.

S4:

1. Open. Challenges came only on world connections: the first before `WORLD_LOGIN_FINISHED`, then every 120 s.
2. `WORLD_PRE_CHALLENGE` has a field, and no empty frame comes before `WORLD_LOGIN`.
3. The success form is confirmed.
4. Answered: the ack-ack is `{0: 1}`, and map data lives with its world connection.
5. Confirmed, with much more content in between.
6. Open. The official content is listed in [research/s2b-s7a-login-anatomy.md](research/s2b-s7a-login-anatomy.md) section 5.
7. The channel is the negative world id. Whether the client accepts troved's positive one is UNKNOWN.
8. Answered: `WORLD_LOCAL_PLAYER_LOADED` field 2.
9. Refuted: see section 4's note.
10. Answered: yes.
11. The client is never silent.
12. Real movement is a net event, and `MAX_RELAYED_MOVEMENT` never sees it.
13. The client's events in game are mostly `Ping`, `FinishPing`, `MovementUpdate` and `SetInput`. The class numbers are in section 4's note.
14. The official server never sends `SetClass` to a client.

## 7. What S7b and S7c must find

Block edits, cornerstones and world changes work in trove-world and nowhere else. Their messages are unknown, so troved invents none. Each has a domain path that a wire binding will call: the methods of troved's world host, reachable as `troved::WorldOps` for tests and tools. trove-world already produces the events to replicate (`BlocksChanged`, `CornerstonePlaced`, `CornerstoneRemoved`, `PlayerDespawned`), and troved drops them until a message exists. A binding then needs, feature by feature:

S7b (world data, docs/08):

1. The chunk format: what `WORLD_MAP_DATA` and any chunk message carry, the chunk size (trove-world's placeholder is 16 blocks, `provisional::DEFAULT_CHUNK_EDGE`), whether blocks travel as palette indices, and how air is written. trove-world serves a chunk as `Instance::chunk_blocks`.
2. The server message that changes blocks for the players present (`WorldEvent::BlocksChanged`).
3. The real movement ticks, how far the official server replicates movement (trove-world uses 128 blocks), and the despawn message (`WorldEvent::PlayerDespawned`; S7a item 9 lists every id on the wire).
4. Where the client learns its own position and state (`WORLD_PLAYER_FULL_DATA`; S4 item 8).

S7c (actions):

5. The block edit request: its message and fields (position, block, any rotation or face) and how the server refuses one. trove-world's refusal carries the block that is there, so the client can be corrected. Entry point: `WorldOps::edit_block`.
6. Cornerstones: the messages that place, save and pick up a cornerstone, and how its blocks reach the players (H9: possibly as map data). Also its real size and anchor; the placeholders are 40 × 40 × 40 blocks with the anchor at 20, 8, 20. Entry points: `place_cornerstone`, `save_cornerstone`, `remove_cornerstone`.
7. World change: what a portal or the hub button sends; `SD_JOIN_WORLD`, `SD_ATLAS_JOIN` and the `RequestSpecificWorld` net event are the leads. Also whether the server answers with a new `NET_NM`, so that the client reconnects to another world port, or moves the session in place. Entry point: `request_world_change`, then trove-world's `transfer`, or a leave and a join.
8. Classes: which number names which class, to replace the INFERRED table of section 4 (`ClassNumbering::from_stems`, or trove-world's `ClassCatalog::with_ids`), and how the official server tells other clients about a class change.

Observed in S1 ([research/s1-gameplay-messages.md](research/s1-gameplay-messages.md) sections 3 to 7, [research/s2b-s7a-login-anatomy.md](research/s2b-s7a-login-anatomy.md) section 6):

1. `WORLD_MAP_DATA` is `{0: x, 1: z, 2: zlib column of about 198 KB}`, in 16-block columns sent 64 at a time. The block encoding is UNKNOWN, and a third of the payloads were lost to redaction.
2. Most likely 0x0F1C50FA, but all of its payloads were dropped. Block damage and regeneration travel as 0x04FC4D4C on map data.
3. `MovementUpdate` at 5 Hz. Players replicate at any distance, other entities within about 90 blocks. Players leave by 0x0AA401B5, other entities by `WORLD_ENTITY_POSITION`.
4. `WORLD_LOCAL_PLAYER_LOADED` field 2.
5. `BeginOrQueueInteraction` followed by item RPCs (`SetPlacement`, `SetTarget`, `DamageBlocks`, `ConfirmBlockDestruction`), with integer block positions and no palette index. No refusal was seen.
6. Placement is `BeginOrQueueInteraction` on a plot entity. The server answers with `PlayClaimEffect`, 12 placeables and 4 map-data messages, and the layout rotates with the plot. Save, pick-up and size were not seen.
7. A new `NM_WORLD_INFO` and a full reconnect, not a move in place. The `AUTH_RESP1` token is reused.
8. Partly answered: 6, 7, 9, 11 and 0 are known. The others learn of a change through the player's entity update.

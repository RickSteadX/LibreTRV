# Protocol description

This folder describes the TRV wire protocol per client build, in YAML. `libretrv-schema` loads and validates it (`Catalog::load("protocol")`), `crates/libretrv-codec/build.rs` turns it into Rust types (`libretrv_codec::generated`) at every build, and `libretrv-codec` decodes, redacts and encodes messages with it. `trvcap` (`crates/libretrv-tools`) uses it to decode, redact and compare captures.

`libretrv-entity` reads `components/` when it is built, and checks every entity component body that trvd builds or reads against it. trvd uses it to build each player's entity and the view of that entity that other players get.

Supporting a new client build should mean adding a profile and, when the messages changed, a new schema set. Code changes should be the exception.

## Layout

```
protocol/
  README.md
  seeds/p1-messages.yaml research input (read-only)
  seeds/exe-103-457/kinds.txt       the 103-457 exe's field and net-event kinds the tests check (read-only)
  profiles/<BUILD>.yaml             one per client build
  components/p1-103-457.yaml        the entity component classes of the 103-457 exe, which libretrv-entity reads
  schemas/<set>/
    schema.yaml                     set metadata
    types.yaml                      top-level type table: name -> id, direction, connection, provenance
    inner_types.yaml                types carried inside envelopes (same id space)
    messages/*.yaml                 field layouts, one message per mapping key
    enums/*.yaml                    named integer values
    blobs.yaml                      layouts of typed blobs inside wire-6 fields
    netevents.yaml                  optional: the net events of WORLD_NET_EVENT, by name
```

The seeds, the component YAML and the `exe-103-457` set were read out of the client's exe by the protocol
map's Ghidra pipeline, which lives outside this repository.
`seeds/exe-103-457/kinds.txt` is the cut of its seeds that `crates/libretrv-schema/tests/exe_103_457.rs` checks
the set against; the full seeds are `git show 4ed5f73e:protocol/seeds/exe-103-457/messages.json` (and
`netevents.json`).

Keep mapping keys sorted by name and fields in ascending field number. Write type ids as `"0x"` plus eight hex digits, quoted (`"0x0609C1E0"`). Long notes go in quoted strings wrapped at about 120 columns (`>-` also loads). Together these keep `git diff` between two builds readable.

## Names in the code

Comments across the repository use a few short names:

- S1 is one official session recorded with client build `STABLE-103-455-A-339046`. Its redacted cuts feed tests and
  trvd's captured world-entry content.
- P1, P2, P4 and P5 are the prior-art projects in [THIRD_PARTY_NOTICES.md](../THIRD_PARTY_NOTICES.md): P1 is
  NepoOwen/trove-network-client, P2 NepoOwen/rose-launcher, P4 AallynReed/BetterTroveTools and P5 Zheneq/EvoS.
- `FUN_14...` names a function of the 103-457 client exe by its address, as Ghidra labels it.
- "The exe" is the client's `Trove_x64.exe`; "the install" is the game's files under `Games/Trove/Live`.

## Profiles

A profile names a build, the files that fingerprint it, the string its handshakes carry, the frame-layer parameters and the schema set it speaks. Excerpt from `profiles/STABLE-103-457-A-339204.yaml`:

```yaml
build: STABLE-103-457-A-339204
manifest_version: STABLE-103-457-A-339204
status: provisional
schema_set: exe-103-457
executables:
  Trove_x64.exe: 9b482316d5512f196fbe4d49288167e3479e13a6a335791cce10152a3a2828a0
version_check:
  value: STABLE-103-457
  status: confirmed
  rule: "the first three dash-separated parts of the manifest version, upper-cased ..."
framing:
  cipher: aes-128-cfb128
  padding: x923-16
  compression: zlib-per-direction-sync-flush
  key: {source: exe, file: Trove_x64.exe, offset: "0x010DF9D0", len: 16, sha256: f61a6c5e...}
  iv: {source: exe, file: Trove_x64.exe, offset: "0x010DF9E0", len: 16, sha256: 93a22d7b...}
  status: confirmed
```

| Key | Meaning |
|---|---|
| `build` | Build id. Must equal the file name. |
| `manifest_version` | First line of the install's `manifest.txt`, without `version `. One profile per manifest version, so a lookup by install is unambiguous. |
| `status` | `provisional` (built from prior art and static checks) or `supported` (verified end to end). |
| `schema_set` | A directory under `schemas/`. |
| `executables` | Files relative to the `Live` folder and their SHA-256. A digest may appear in one profile only, so a lookup by exe hash is unambiguous. |
| `version_check` | `value` sent in field 0 of both handshakes, `status` (`inferred` or `confirmed`) and the `rule` that derives it. `libretrv_schema::derive_version_check` implements the current rule. |
| `framing` | Cipher, padding and compression names, then where the AES key and IV sit in the exe: `source: exe`, `file`, `offset` (quoted hex), `len` (16 for AES-128) and the SHA-256 of the bytes. Never the bytes themselves. |
| `exe_registry` | Optional. Ids the exe registers with its message base constructor that the schema set does not name, with their hit counts, plus the `total` of registered ids. Useful when an unknown id shows up in a capture. A set read from the exe names every id, so its profile's `unnamed` is empty (`{}`), as in the 103-457 profile. |
| `notes` | Free text. |

`libretrv_codec::load_framing_keys` reads the key and IV from the game install at these offsets and refuses them unless both digests match. `load_framing_keys_from_secrets` reads `secrets/framing-p1.yaml` (git-ignored) instead.

## Schema sets

Three sets exist:

- `p1-103-453` is prior art P1's view of the message layer.
- `p1-103-455` is a copy of `p1-103-453`, corrected and extended from the S1 capture of STABLE-103-455-A-339046 as proposes: renamed and added types, observed field maps, signed world ids and privacy marks. The 103-455 profile names it, the captures of October 2026 record it, and `trvcap decode` and `opcodescan` read it with `--schema-set p1-103-455`.
- `exe-103-457` is the message layer of STABLE-103-457-A-339204 as its exe defines it. It holds every type the exe registers (411 top-level, 18 inner) with the field numbers and kinds read from `Trove_x64.exe` (`seeds/exe-103-457/`), the names, notes, examples and marks of `p1-103-455`, and the net events in `netevents.yaml`. The protocol map's `export_schema.py` wrote it, and its generated module is `libretrv_codec::generated::exe_103_457`. The 103-457 profile names it, and trvd and libretrv-client speak its generated types. trvd refuses a profile that names another set.

The committed files of all three sets are kept compact: a field, net event or short mapping that fits goes on one flow line (`- {num: 0, name: unknown_0, kind: int, int: u32}`), and an entry with longer text stays in block style as in the examples below. Both styles load the same. `export_schema.py` writes block style, which is also fine to commit.

`schema.yaml` holds the set's `name` (equal to its directory), `description`, `status`, `source` and `notes`.

`types.yaml` maps each top-level type name to its entry:

```yaml
AUTH_LOGIN:
  id: "0x06BC3345"
  direction: c2s            # c2s | s2c | both | unknown
  connection: as            # as | world | mapdata | any | unknown
  also_on: []               # other connections it was seen on
  provenance:
    source: "P1/src/utils/proto/type_names.hpp:21, label Login(auth); P1 encodes it"
    exe_hits: 2
    verified_on: []         # build ids whose captures confirmed the entry
  notes: ""
```

In `exe-103-457` a type's `provenance.exe` also gives the exe's addresses for it, quoted `0x` and 1 to 16 hex digits, as the seed has them. They are the message constructor `ctor`, the typed struct's `vtable` and `struct_vtable`, the `schema_builder`, and two lists: `handlers` (receive handlers) and `builders` (functions that construct it).

`inner_types.yaml` has the same shape for types that travel inside an envelope or as an embedded struct (wire 23, kind `struct` below) and never at the top level. Each inner type must be listed by some envelope's `inner` or named by some `struct` field. They share the id space with top-level types, and the same id can mean different things in different places. In `p1-103-453`, `0x087ED254` is `AUTH_USER_ACK_REQ` at top level, `SD_SET_USERNAME` inside `AUTH_SESSION_DATA` and `NM_USERNAME` inside `NET_NM`.

A type that travels both at top level and inside an envelope can instead stay in `types.yaml` and be listed in the envelope's `inner`. `p1-103-455` does that for every such id, since S1 showed that one id names one message class wherever it travels. There, `0x087ED254` is `NM_USERNAME` in every scope, and `CHAT_MESSAGE` is one entry for its top-level, `NET_NM` and struct uses.

Every type needs a message entry in `messages/*.yaml`, even an empty one (`fields: []`). A message entry that is no type is a nested struct and must be used by some `kind: message` field.

### Messages

```yaml
WORLD_POST_LOGIN_ACK:
  fields:
    - num: 0
      name: account_id
      kind: int
      int: u64
      sensitive: account_id
      notes: "Glyph accountId"
    - num: 1
      name: session_nonce
      kind: int
      int: i32
      sensitive: secret
  examples:
    - hex: "0e 00 00 00 bf 5c dc 05 03 ce c2 f1 05 0a 09 13 4d 0f"
      note: "fake: account 12345678, nonce -5, token 77"
  notes: "..."
  cite: "P1/src/world/world_messages.cpp:99-109"
```

Message keys:

| Key | Meaning |
|---|---|
| `fields` | Numbered fields in ascending order. |
| `unnumbered_fields` | Fields prior art describes without a number (`name`, `kind`, `notes`). Documentation only; codecs never match them. |
| `envelope` | Marks the message as an envelope (see below). |
| `unknown_fields_sensitive` | Sensitivity for every field the entry does not name. `AUTH_RESP2` uses `secret` because its whole content is a session token of unknown layout. |
| `examples` | Whole top-level messages in hex, header included, with fake values. Set `clean: false` when decoding the example reports anomalies on purpose. `schema_examples_round_trip` in `crates/libretrv-codec/tests/exe_103_457.rs` round-trips every example of schema set exe-103-457. |
| `notes`, `cite` | Free text and citations. |

Field keys: `num`, `name` (snake_case), `kind`, then by kind `int` (`u8` to `u64`, `i8` to `i64`), `message`, `codec`, `enum` or `items`, and optionally `force_wire`, `optional`, `repeated`, `const`, `default`, `sensitive`, `free_text` and `notes`.

| Kind | Accepted on receipt | Written as | Generated Rust type |
|---|---|---|---|
| `int` | wires 0, 1, 2, 3 | the value rule, or `force_wire` | the `int` type |
| `bool` | wires 0 and 1 (0 or 1 on wires 2 and 3) | wire 0 or 1 | `bool` |
| `string` | wire 6, UTF-8 | wire 6 | `String`, or `Secret<String>` when secret or personal |
| `bytes` | wire 6 | wire 6 | `Bytes`, or `Secret<Vec<u8>>` |
| `message` | wire 6 holding a field sequence that ends in `0x0F` | wire 6 | the nested struct |
| `blob` | wire 6 | wire 6 | `Blob { codec, bytes }` |
| `envelope_payload` | wire 6 | wire 6 | `EnvelopePayload` |
| `f32` | wire 5 under a Float hint: four bytes, a little-endian float; wires 0 and 1 as 0.0 and 1.0 | 0.0 as wire 0, 1.0 as wire 1, else wire 5 | `F32Bits` |
| `f64` | wire 5: eight bytes, a little-endian double; wires 0 and 1 as 0.0 and 1.0 | 0.0 as wire 0, 1.0 as wire 1, else wire 5 | `F64Bits` (the bits, so that every value compares and re-encodes exactly) |
| `byte` | wire 4: one byte; wires 0 and 1 as 0 and 1 | 0 as wire 0, 1 as wire 1, else wire 4 | `u8` |
| `result` | wire 6 under a Result hint: a zigzag code, a varint length and the text, with no length in front | wire 6 | `ResultValue` |
| `struct` | wire 23: a varint type id, then that type's fields and their own `0x0F` | wire 23 | the struct of `message`, or `RawMessage` without one |
| `list` | wire 31: a varint count, then that many values tagged with field 0 | wire 31 | `Vec` of the item type |
| `any` | any wire | as received | `RawValue` |

The wires of `f64`, `struct` and `list` are seen in S1. Wire 4 is one byte, read as `RawValue::Byte`. A float's four bytes on wire 5 and a result's code and text on wire 6 come from the exe's writers and readers. So does the rule that writes 0 and 1 as wires 0 and 1 (bit for bit, so negative zero stays wire 5). The wire does not tell a float from a double or a result from bytes. So a set's generated `HINTS` name every `f32` and `result` field of every type with an id, and only the `_hinted` parsers of `libretrv_codec` read them. Such a field cannot sit in a nested `message` without an id. A `list` of them takes the hint on its own field. The extended wires 7, 39, 47, 55 and 63 have no known payload; a message that uses one does not parse.

A `struct` field may name its type with `message:`, which must be a message with a type id (in `types.yaml` or `inner_types.yaml`); a struct carrying another id then decodes as the type its id names, with an anomaly. Without `message:`, the id on the wire picks the layout: the top-level type with that id, else the inner type with that id. A `list` field names its item kind with `items:`, a mapping with the item's `kind` and that kind's own attributes (`int`, `message`, `codec`, `enum`, or `items` again for a list of lists). Items take any kind but `envelope_payload`. The example is taken from `p1-103-455`, without the notes:

```yaml
SD_SEND_CHAT:
  fields:
    - {num: 0, name: chat, kind: struct, message: CHAT_MESSAGE}
NM_SOCIAL_LIST:
  fields:
    - num: 0
      name: entries
      kind: list
      items: {kind: struct, message: SOCIAL_ENTRY}
MAPDATA_PING:
  fields:
    - {num: 0, name: seconds, kind: f64, optional: true}
```

The value rule writes 0 as wire 0, 1 as wire 1, negatives as wire 2 (zigzag) and everything else as wire 3. `force_wire: varint` or `zigzag` records a sender that ignores it: P1 always writes the AUTH_LOGIN account id with tag `0x13`, so that field has `force_wire: varint`. Decoders accept every integer wire either way.

`optional: true` gives `Option<T>`, `repeated: true` gives `Vec<T>`. A `const` is the value the field always carried, in prior art or in a capture (the notes say which); `int`, `bool`, `string` and `bytes` fields take one, a `bytes` constant written as hex text (`const: "3e 50 00 04"`). Generated `Default` impls use it, so a field whose constant the sender always writes is required, not optional. The schema-driven decoder reports a different value as an anomaly. The typed decoder accepts any value.

A `default` is the value the receiver takes for a field the message leaves out, as the exe's constructor sets it. `int`, `bool`, `string`, `bytes`, `f32`, `f64` and `byte` fields take one, but not together with `const`, `optional` or `repeated`. The generated `Default` impl uses it, and typed decoding fills an absent field from it. Typed encoding still writes every field: leaving out a field at its default is a sender's choice, not the schema's.

`sensitive` is `none`, `secret` (tickets, signatures, session tokens), `account_id` or `personal` (emails, player names). Generated `Debug` prints these as `<secret N bytes>`, `<account_id>` or `<personal N bytes>`. `libretrv_codec::decode` does the same in its text and JSON output.

On a `struct` or `list` field the mark applies to every value inside. `decode` keeps the shape and masks each value, generated `Debug` prints one placeholder per value (`None` for an absent one), and the redactor treats each value as marked, as far as the value can carry the mark. Under `personal` the redactor rewrites text and bytes only (an integer only when it equals a known account id or token). Under `secret` or `account_id` a double, a float or a byte becomes 0 and a boolean stays.

A list takes the marks its items can: `personal` on a list of strings, bytes, results or structs, `account_id` on a list of integers or strings, `secret` on a list of anything but booleans, bytes, floats and doubles. Marks inside a struct's type apply wherever that type travels. A struct whose id is not the type its field names is laid out by its id and masked with the strongest mark the named type carries. An `f32`, `f64` or `byte` takes no mark. A `result` takes `secret` or `personal`: the redactor rewrites its text and keeps its code, and `decode` and `Debug` hide both.

`free_text: true` on a `personal` string says it is free text such as a chat line. The redactor replaces it where it is marked. It searches for copies elsewhere only when the text is 8 bytes or more, or more than one word, since a short line is often a common word that also occurs in asset paths. Personal text becomes an email pseudonym only when the whole text is one address; a chat line that holds an address becomes `player<k>`.

`libretrv_codec::Redactor` replaces marked values in captures. Run `Redactor::learn` over every message of a capture first, then `Redactor::apply` on each (or `Redactor::apply_payload` on each segment payload, which also drops bytes that do not parse). That way a value seen unmarked before its marked occurrence is caught too.

### Envelopes

`AUTH_SESSION_DATA` and `NET_NM` carry an inner field sequence whose layout depends on another field:

```yaml
NET_NM:
  envelope:
    payload_field: 1        # a field of kind envelope_payload
    type_field: 2           # an int field of type u32 holding the inner type id
    inner: [NM_RECV_LOGIN, NM_REQUEST_NAME, NM_USERNAME, NM_WORLD_INFO]
```

For each envelope the generator emits an `<Envelope>Inner` enum, `inner()` to decode the payload and `wrap()` to build the envelope around an inner message. An envelope's own fields cannot be `struct` or `list` fields: the generated budget counts one slot for each of them.

### Enums and blobs

`enums/*.yaml` maps an enum name to `repr`, `values` (`name: value`, or `name: {value, notes}`), `notes` and `cite`. An `int` field can refer to one with `enum:`. The generator emits the values as constants.

`blobs.yaml` describes layouts carried inside wire-6 fields (`NetEventParams`, `ReflectionBody`, ...). The message codec keeps blobs as bytes. `NetEventParams` has its own reader and writer, `libretrv_codec::netevent` (below), and libretrv-entity reads entity bodies against `components/`; the other layouts are for tools and later decoders. A blob may `wraps` another after a `transform` (`ZlibReflectionBody` is zlib around `ReflectionBody`).

A layout may mark parts of itself that the codec knows how to find (`libretrv_codec::blob`), `personal` or `secret`. The one part so far is `entity_name`, an entity's name: in `p1-103-455`, `ReflectionBody` marks it personal, so another player's name inside the zlib entity of `WORLD_PLAYER_FULL_DATA` counts as marked. A blob that wraps another takes its marks. `decode` seals such a blob whole and keeps its parts for code that needs them. The redactor learns the parts, so it scrubs their copies elsewhere too. It overwrites them in place with the same length and compresses the stream again. A blob whose parts it cannot find is dropped.

```yaml
ReflectionBody:
  layout: "..."
  marks:
    - {part: entity_name, sensitive: personal}
```

### Net events

`netevents.yaml`, optional, lists the net events of `WORLD_NET_EVENT` by name, the string the client compares when it handles or sends one. An entry has `component` (field 4 of the event, an unsigned integer), `params_handled` and `params_sent` (each a list of parameter lists, one per handler or sender) and `notes`. In `exe-103-457` the names and parameter lists are from the exe. `component` is given only where one component handles the event, or, for an event the client only sends, where the S7 catalogue showed it. For the others the notes name the handling components.

```yaml
AddFavorite:
  component: 362
  params_handled:
    - [int64]
  params_sent:
    - [int64]
```

Parameter kinds are `int`, `uint`, `uint_or_bool`, `bool`, `int64`, `string`, `float`, `double`, `vec3f`, `vec3i`, `quaternion`, `color4`, `matrix`, `result`, `list[int]`, `list[string]`, `list[int64]`, `list[int,string]` and `list[int,int64]`. A handler that reads through a helper lists fewer kinds than it reads, and `uint_or_bool` is a kind-1 read that does not tell the two apart, so the lists describe events and never refuse one. The generator emits a `net_events` module per set: `names` (one constant per event), `component(name)` and `SIGNATURES`, sorted by name; trvd takes its field-4 constants from `component` when it is built.

`libretrv_codec::netevent` reads and writes the `NetEventParams` blob for trvd, libretrv-client and libretrv-tools: `[kind][value]` pairs with kinds 0, 1 and 3 to 12, kind 11 a list. A text is kept as a `Secret` that `Debug` never shows. One parameter carries no kind, the Result that `OnTransferItemResponse` sends second; `parse_params_as` reads it where a signature of `SIGNATURES` puts a `result`.

## What loading checks

`Catalog::load` reads every file before it reports, then lists each problem with its file and key path. It rejects:

- duplicate type ids among top-level types, duplicate names, and types that share an id within one envelope;
- references to unknown messages, blob codecs, enums or inner types, types without a message entry, messages nobody uses, and inner types no envelope carries and no `struct` field names;
- two fields with one number, and fields out of order;
- attributes that do not fit the kind, such as an `int:` on a string, `items:` on anything but a list, or `force_wire` on a non-integer. The same goes for a `const` outside the integer range or on a kind without constants, a sensitivity the kind cannot carry, `free_text` on anything but a personal string, and a list without `items` or of envelope payloads;
- `struct` or `list` fields on an envelope;
- an `f32` or `result` field in a message without a type id, and types that share an id but differ in their `f32` and `result` fields (the hints are per id);
- a `default` on a kind that takes none or beside `const`, `optional` or `repeated`, and a `provenance.exe` address that is not `0x` and 1 to 16 hex digits;
- in `netevents.yaml`, a name that is empty or holds whitespace, and a parameter kind outside the list above;
- blob marks that are not `personal` or `secret`, that name a part twice, or that sit on a blob with a `transform`;
- a `struct` field naming a message without a type id;
- nested or embedded messages that contain themselves, directly or through lists;
- profiles that name an unknown schema set, or whose build differs from the file name;
- malformed digests or offsets, a key or IV length the cipher does not use, and paths that leave the install folder;
- a digest or a manifest version listed by two profiles;
- registry ids that the profile's schema set already names;
- unknown YAML keys, which catches typos.

## Provenance rules

- Every type entry cites where its id comes from in `provenance.source`. `exe_hits` counts little-endian occurrences in `Trove_x64.exe` of STABLE-103-455-A-339046; in `exe-103-457`, the types `p1-103-455` does not name carry their 103-457 counts, which the 103-457 profile listed until it named this set. Every type of `exe-103-457` has its `provenance.exe` addresses from the exe seeds (`git show 4ed5f73e:protocol/seeds/exe-103-457/messages.json`).
- `verified_on` stays empty until a capture of a build confirms the entry. Then add that build id. An empty `verified_on`, `notes` or `cite` may be left out; they default to empty.
- Mark a reading nobody states as inferred and a claim a review could not confirm as unverified, as the research notes do.
- Examples and notes use fake values only: account 12345678, channel 123, `example.invalid` addresses, placeholder tickets. Never put a ticket, signature, account id, email, capture byte or key byte here. Profiles carry key and IV offsets and digests only.
- Files derived from prior art say so in a header comment with repository, commit and license; see THIRD_PARTY_NOTICES.md.
- `seeds/` is research input and is not edited. The p1 sets were converted from `seeds/p1-messages.yaml` once and are maintained by hand from now on; `exe-103-457` was written from the exe seeds (now `git show 4ed5f73e:protocol/seeds/exe-103-457/messages.json` and `netevents.json`; `seeds/exe-103-457/kinds.txt` keeps the kinds the tests check) and a copy of `p1-103-455` by the protocol map's `export_schema.py`.

## Commands

```sh
cargo build -p libretrv-codec      # regenerate the message types of the sets build.rs names
cargo test -p libretrv-schema -p libretrv-codec -p libretrv-proto-gen
```

`crates/libretrv-codec/build.rs` generates a fixed list of sets into `OUT_DIR`, formatted by prettyplease: `exe-103-457`, `p1-103-455`, `p1-103-453` and the generator's test fixture (`crates/libretrv-codec/tests/fixtures/gen-fixture/`). A new set needs a line there and in `crates/libretrv-codec/src/generated/mod.rs`.

## Migrating after a client patch

The install is read-only throughout. Run the commands against the `Live` folder of the patched client (the workspace copy lives at `Trove/Games/Trove/Live`).

1. Fingerprint the build.

   ```sh
   LIVE=<install>/Games/Trove/Live
   head -1 "$LIVE/manifest.txt"
   sha256sum "$LIVE/Trove_x64.exe" "$LIVE/xldr_Trove_GL_loader_x64.exe"
   ```

2. Add a profile. Copy the newest profile, `profiles/STABLE-103-473-A-340151.yaml`, to `profiles/<BUILD>.yaml` and update `build`, `manifest_version`, `executables` and `version_check.value`. Keep `status: provisional`, and set the `status` of `version_check` and `framing` to `inferred` until a client or a capture of the build confirms them. Then raise the profile count in `catalog_loads` (`crates/libretrv-schema/tests/protocol.rs`) by one and name the build in its comment, and commit the profile with it: a clone without the profile falls back to an older one. A running trvd reads the profiles at start, so restart it.

3. Check the key and IV. `cargo test -p libretrv-codec --test keys` picks the profile whose `manifest_version` matches the install's `manifest.txt` and verifies both digests at the profile's offsets. It never prints key bytes.

   ```sh
   TRV_INSTALL="$LIVE" cargo test -p libretrv-codec --test keys
   ```

   A digest mismatch means the bytes moved or changed. Find them again with the method, then update `offset` (and `sha256`, if the bytes changed) in the profile.

4. Capture one official session on the new build, with redirection off. It is a passive capture of the client's traffic; the capture tooling is not part of this repository. Process it in the same sitting: run the commands below from the session directory on the tmpfs (`$XDG_RUNTIME_DIR/trvcap/<session>/`), then delete the raw capture and the unredacted session file. `meta.yaml` is the session's `trv-capture-meta/1` record: the install's `Live` path, manifest version and exe digests (`crates/libretrv-tools/src/meta.rs`). Build trvcap first with `cargo build --release -p libretrv-tools`.

   ```sh
   trvcap extract --pcap raw.pcap --meta meta.yaml --out session.jsonl
   trvcap redact session.jsonl --out <session>.redacted.session.jsonl
   ```

   `extract` picks the profile by the manifest version and exe digest that `meta.yaml` recorded (`--profile <BUILD>` overrides it). It reads the key and IV from the install (`--install <Live folder>`), or from `--secrets <dir>` holding `framing-p1.yaml`. Its summary includes the S2 self-check: PASS when each AS connection starts with an `AUTH_HANDSHAKE`, shown with the version string it carries. Compare that string with `version_check.value`. A FAIL (exit 4) means the key and IV moved, or the client re-keyed with its optional RSA key exchange; report it before any further official session. Only the redacted file outlives the sitting.

5. See what changed, from the redacted session.

   ```sh
   trvcap opcodescan <session>.redacted.session.jsonl
   trvcap replay --offline <session>.redacted.session.jsonl
   trvcap decode <session>.redacted.session.jsonl --type <NAME_OR_ID>
   ```

   `opcodescan` lists every type id with counts, directions, connection roles and sizes. It marks each one as named in the schema set, registered in the exe but unnamed (the profile's `exe_registry`), or unknown, and lists the schema types that never appeared. `replay --offline` re-encodes every message and re-seals every frame with test keys; it exits 5 on any difference. `decode` masks sensitive values and lists, per message, what does not fit the schema. `decode` and `opcodescan` read the session with the schema set it recorded at extract time, unless `--schema-set <name>` names another set under `schemas/`; both say which set they used. `decode` takes another set only for a redacted file, since an unredacted one is masked by the sensitivity marks of the set it was extracted with.

6. Decide on the schema set. Type ids did not change between the builds compared so far (103-457 registers the ids of 103-455), so start from the current set, `exe-103-457`. Never edit a set in place: older builds and the captures keep their layouts. A new set comes one of two ways:

   - From the exe, as `exe-103-457` did: re-import the new exe into the protocol map's Ghidra project and rerun the pipeline and its exporters (outside this repository) into new seeds and a new set (the 103-457 seeds are `git show 4ed5f73e:protocol/seeds/exe-103-457/messages.json` and `netevents.json`). The exporters were written for 103-457: `export_schema.py` names that build and set (`BUILD`, `SET_NAME`) and starts from `p1-103-455` (`--base`), so a new build adapts them first and starts from `exe-103-457`.
   - From captures, as `p1-103-455` did: copy the current set and edit `types.yaml` and `messages/` from the capture analysis.

   ```sh
   cp -r protocol/schemas/exe-103-457 protocol/schemas/<new-set>
   ```

   Set `name:` in the new set's `schema.yaml` and the new profile's `schema_set`. Review the result:

   ```sh
   trvcap schemadiff --from protocol/schemas/exe-103-457 --to protocol/schemas/<new-set>
   trvcap schemadiff --from protocol/profiles/STABLE-103-457-A-339204.yaml --to protocol/profiles/<BUILD>.yaml
   ```

   `schemadiff` lists type ids added, removed, renamed or renumbered and field changes per message. Sensitivity changes get a list of their own, since they decide what redaction hides. Between two profiles it also compares the digests, the key and IV locations and the exe registry. trvd (`protocol::SCHEMA_SET`) and libretrv-client (`choices::msgs`) speak only the generated types of `exe-103-457`, so a new set also means pointing them at its generated module.

   When the profile's `schema_set` moves, also remove from its `exe_registry.unnamed` every id the new set names, since loading refuses a registry id that the profile's set names. For `p1-103-455` that was 25 ids, for `exe-103-457` all 359.

   Then read the kept redacted session with the new set. Its raw data was purged in the sitting it was captured in, so this is the only way to check the set against the capture:

   ```sh
   trvcap opcodescan <session>.redacted.session.jsonl --schema-set <new-set>
   trvcap decode <session>.redacted.session.jsonl --schema-set <new-set> --type <NAME_OR_ID>
   ```

   The session still records the set it was extracted with, and the output names both. `opcodescan` then marks every type the new set names as named, and `decode` lists what still does not fit.

7. Test; the build regenerates the message types.

   ```sh
   cargo test -p libretrv-schema -p libretrv-codec -p libretrv-proto-gen
   ```

8. Once captures of the build confirm entries, add the build id to their `verified_on`, set `version_check.status` and `framing.status` to `confirmed`, and move the profile to `status: supported`.

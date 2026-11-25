//! The GUI end to end: trvd in-process with a made-up item and the synthetic mobs, the GUI on
//! its admin socket, and plain HTTP requests as a browser sends them. The token and the access
//! checks hold, and the page's calls reach trvd: an account allowed and skipped, the worlds
//! listed, an item granted, a puppet added and teleported within the hub, mobs spawned beside it,
//! and trvd's own refusals passed back. Accounts and names are made up.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use libretrv_admin_gui::{Gui, Settings};
use libretrv_client::FramingKeys;
use libretrv_content::tables::{ItemCatalog, ItemDef};
use libretrv_store::Store;
use libretrvd::world::content::MobCatalog;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const POTION: &str = "item/zq_potion";

/// The made-up Glyph id of the player.
const GLYPH: u64 = 900_000_000_000_991;

/// The version-check string of the test server.
const VERSION: &str = "STABLE-103-455";

/// Upper bound for a client wait.
const WAIT: Duration = Duration::from_secs(5);

/// An answer: status, headers (lower-case names) and body.
struct Answer {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl Answer {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|_| panic!("not JSON: {}", self.body))
    }
}

/// Sends `head` (request line and headers, without the blank line) and `body`; reads to the end.
async fn send(addr: SocketAddr, head: &str, body: &str) -> Answer {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let request = if body.is_empty() {
        format!("{head}\r\n\r\n")
    } else {
        format!("{head}\r\nContent-Length: {}\r\n\r\n{body}", body.len())
    };
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut bytes = Vec::new();
    tokio::time::timeout(Duration::from_secs(60), stream.read_to_end(&mut bytes))
        .await
        .expect("the GUI answers")
        .unwrap();
    let text = String::from_utf8(bytes).unwrap();
    let (head, body) = text.split_once("\r\n\r\n").unwrap();
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .unwrap()
        .split(' ')
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let headers = lines
        .map(|line| {
            let (name, value) = line.split_once(": ").unwrap();
            (name.to_ascii_lowercase(), value.to_owned())
        })
        .collect();
    Answer {
        status,
        headers,
        body: body.to_owned(),
    }
}

/// The GUI under test and what a browser holds of it.
struct Browser {
    addr: SocketAddr,
    host: String,
    token: String,
}

impl Browser {
    async fn get(&self, target: &str, cookie: bool) -> Answer {
        let cookie = if cookie {
            format!("\r\nCookie: libretrv_admin_gui={}", self.token)
        } else {
            String::new()
        };
        send(
            self.addr,
            &format!("GET {target} HTTP/1.1\r\nHost: {}{cookie}", self.host),
            "",
        )
        .await
    }

    /// A call as the page makes it: token header, JSON body, its own origin.
    async fn call(&self, body: Value) -> Answer {
        send(
            self.addr,
            &format!(
                "POST /api/call HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\n\
                 Content-Type: application/json\r\nX-TRV-Token: {}",
                self.token,
                host = self.host
            ),
            &body.to_string(),
        )
        .await
    }

    /// A call that trvd answers with a result; returns the result.
    async fn ok(&self, body: Value) -> Value {
        let answer = self.call(body.clone()).await;
        let reply = answer.json();
        assert_eq!(answer.status, 200, "{body}: {reply}");
        assert_eq!(reply["ok"], json!(true), "{body}: {reply}");
        reply["result"].clone()
    }
}

fn content() -> Arc<libretrvd::libretrv_world::WorldContent> {
    let items = vec![ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(POTION)
    }];
    Arc::new(
        Arc::unwrap_or_clone(libretrvd::world::tables::placeholder())
            .with_items(ItemCatalog::from_items(items)),
    )
}

/// Unix socket paths are limited to 108 bytes, so the socket's directory is short.
fn short_tempdir() -> tempfile::TempDir {
    let base = std::env::temp_dir();
    let base = if base.as_os_str().len() <= 60 {
        base
    } else {
        "/tmp".into()
    };
    tempfile::Builder::new()
        .prefix("tgui")
        .tempdir_in(base)
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_page_drives_trv_through_the_admin_socket_with_its_token_only() {
    let dir = tempfile::tempdir().unwrap();
    let sock_dir = short_tempdir();
    let socket = sock_dir.path().join("admin.sock");
    let store = Store::open(dir.path().join("trvd.db")).unwrap();
    let keys = FramingKeys::new(
        core::array::from_fn(|i| 0x30 + i as u8),
        core::array::from_fn(|i| 0x90 ^ (i as u8)),
    );
    let server = libretrvd::ServerBuilder::new(keys.clone(), VERSION)
        .build_profile("TEST-BUILD")
        .admin_socket(&socket, None)
        .timeouts(libretrvd::Timeouts {
            shutdown_grace: Duration::from_secs(5),
            ..libretrvd::Timeouts::default()
        })
        .hub_entry(Arc::new(libretrvd::HubEntry::synthetic(None).unwrap()))
        .world_content(content())
        .mobs(Arc::new(MobCatalog::synthetic()))
        .store(store)
        .start()
        .await
        .unwrap();

    // A non-loopback address is refused without --allow-remote.
    let refused = Gui::bind(Settings {
        socket: socket.clone(),
        listen: "0.0.0.0:0".parse().unwrap(),
        allow_remote: false,
    })
    .await;
    assert!(matches!(
        refused,
        Err(libretrv_admin_gui::StartError::NotLoopback(_))
    ));

    let gui = Gui::bind(Settings {
        socket: socket.clone(),
        listen: "127.0.0.1:0".parse().unwrap(),
        allow_remote: false,
    })
    .await
    .unwrap();
    let addr = gui.local_addr();
    let browser = Browser {
        addr,
        host: addr.to_string(),
        token: gui.token().as_str().to_owned(),
    };
    assert_eq!(
        gui.start_url(),
        format!("http://{addr}/?token={}", browser.token)
    );
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let serving = tokio::spawn(gui.serve_until(async {
        let _ = stopped.await;
    }));

    // the token
    assert_eq!(browser.get("/", false).await.status, 401);
    assert_eq!(browser.get("/?token=00", false).await.status, 401);
    assert_eq!(browser.get("/app.js", false).await.status, 401);
    let start = browser
        .get(&format!("/?token={}", browser.token), false)
        .await;
    assert_eq!(start.status, 303);
    assert_eq!(start.header("location"), Some("/"));
    let cookie = start.header("set-cookie").unwrap();
    assert!(cookie.starts_with(&format!("libretrv_admin_gui={};", browser.token)));
    assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));
    let page = browser.get("/", true).await;
    assert_eq!(page.status, 200);
    assert!(
        page.body
            .contains(&format!("content=\"{}\"", browser.token))
    );
    assert!(page.header("content-security-policy").is_some());
    for asset in ["/app.js", "/app.css"] {
        assert_eq!(browser.get(asset, true).await.status, 200, "{asset}");
    }
    assert_eq!(browser.get("/nothing", true).await.status, 404);
    // The API wants the header, not the cookie: a page elsewhere cannot send it.
    assert_eq!(browser.get("/api/meta", true).await.status, 401);
    let cookie_only = send(
        addr,
        &format!(
            "POST /api/call HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\n\
             Cookie: libretrv_admin_gui={}",
            browser.token
        ),
        r#"{"method":"status"}"#,
    )
    .await;
    assert_eq!(cookie_only.status, 401);
    let wrong = |head: String| async move { send(addr, &head, r#"{"method":"status"}"#).await };
    let token = &browser.token;
    // A rebound name, a foreign origin, a form post.
    let rebound = wrong(format!(
        "POST /api/call HTTP/1.1\r\nHost: evil.example:{}\r\nContent-Type: application/json\r\n\
         X-TRV-Token: {token}",
        addr.port()
    ))
    .await;
    assert_eq!(rebound.status, 403);
    let foreign = wrong(format!(
        "POST /api/call HTTP/1.1\r\nHost: {addr}\r\nOrigin: http://evil.example\r\n\
         Content-Type: application/json\r\nX-TRV-Token: {token}"
    ))
    .await;
    assert_eq!(foreign.status, 403);
    let form = wrong(format!(
        "POST /api/call HTTP/1.1\r\nHost: {addr}\r\nContent-Type: text/plain\r\n\
         X-TRV-Token: {token}"
    ))
    .await;
    assert_eq!(form.status, 415);
    // The lists.
    let meta = send(
        addr,
        &format!("GET /api/meta HTTP/1.1\r\nHost: {addr}\r\nX-TRV-Token: {token}"),
        "",
    )
    .await;
    assert_eq!(meta.status, 200);
    assert!(
        meta.json()["methods"]
            .as_array()
            .unwrap()
            .contains(&json!("mob.spawn"))
    );

    // calls
    let account = browser
        .ok(json!({"method": "account.allow",
                    "params": {"glyph_account_id": "900000000000991", "display_name": "Guitest"}}))
        .await;
    let id = account["id"].as_u64().unwrap();
    assert!(!account.to_string().contains("900000000000991"));
    // import.skip needs the admin's yes as well as its own confirm.
    let unconfirmed = browser
        .call(json!({"method": "import.skip", "params": {"account": id, "confirm": true}}))
        .await;
    assert_eq!(unconfirmed.status, 400);
    assert_eq!(unconfirmed.json()["ok"], json!(false));
    browser
        .ok(
            json!({"method": "import.skip", "params": {"account": id, "confirm": true},
                    "confirmed": true}),
        )
        .await;

    let worlds = browser.ok(json!({"method": "world.list"})).await;
    assert!(
        worlds
            .as_array()
            .unwrap()
            .iter()
            .any(|world| world["name"] == json!("hub")),
        "{worlds}"
    );

    // An item, by the name as the page sends it, to an account in no world.
    let granted = browser
        .ok(json!({"method": "inventory.grant",
                    "params": {"account": "guitest", "prefab": POTION, "count": 3}}))
        .await;
    assert_eq!(granted["online"], json!(false));
    assert_eq!(granted["slots"][0]["prefab"], json!(POTION));
    assert_eq!(granted["slots"][0]["count"], json!(3));
    let held = browser
        .ok(json!({"method": "inventory.list", "params": {"account": id}}))
        .await;
    assert!(held.to_string().contains(POTION), "{held}");

    // The player logs in with the headless test client and is teleported within the hub.
    let target = libretrv_client::guard::resolve(&server.as_addrs()[0].to_string(), WAIT)
        .await
        .unwrap();
    let mut config = libretrv_client::ClientConfig::new(
        libretrv_client::TestIdentity::new(GLYPH).unwrap(),
        VERSION,
    );
    config.timeouts = libretrv_client::Timeouts::uniform(WAIT);
    let mut player = libretrv_client::Session::new(target, keys, config).unwrap();
    player.login().await.unwrap();
    assert!(player.is_in_game());
    // It reports where it stands, so trvd knows its client has loaded the hub.
    let standing = player
        .own_position()
        .unwrap_or(libretrv_client::Vec3::new(0.5, 90.0, 0.5));
    player
        .send_movement(&libretrv_client::Movement {
            position: standing,
            velocity: libretrv_client::Vec3::new(0.0, 0.0, 0.0),
        })
        .await
        .unwrap();
    let online = browser.ok(json!({"method": "status"})).await;
    assert_eq!(
        online["sessions"][0]["account"]["id"],
        json!(id),
        "{online}"
    );
    let travel = browser
        .ok(json!({"method": "world.tp",
                    "params": {"account": id, "world": "hub", "position": [70.5, 90.0, 60.5]}}))
        .await;
    assert_eq!(travel["changed"], json!(false));
    // Its client is told to stand there.
    let told = player
        .wait_for_event(WAIT, |event| {
            matches!(event, libretrv_client::Event::NetEvent { name: Some(name), .. } if name == "TeleportTo")
        })
        .await;
    assert!(told.is_ok(), "{told:?}");
    // trvd knows where a player stands from its client's movements.
    let at = browser
        .ok(json!({"method": "player.where", "params": {"account": id}}))
        .await;
    assert_eq!(at["world_name"], json!("hub"));
    assert_eq!(at["players"], json!(1));
    // Mobs beside it, and gone again.
    let spawned = browser
        .ok(json!({"method": "mob.spawn", "params": {"account": id, "mob": "spider", "count": 2}}))
        .await;
    assert_eq!(spawned["spawned"], json!(2));
    let removed = browser
        .ok(json!({"method": "mob.despawn", "params": {"account": id}, "confirmed": true}))
        .await;
    assert_eq!(removed["removed"], json!(2));

    // A puppet for a second account; its status gives health only as a percentage.
    let other = browser
        .ok(json!({"method": "account.allow",
                    "params": {"glyph_account_id": "900000000000992", "display_name": "Dummy"}}))
        .await["id"]
        .as_u64()
        .unwrap();
    browser
        .ok(
            json!({"method": "import.skip", "params": {"account": other, "confirm": true},
                    "confirmed": true}),
        )
        .await;
    let puppet = browser
        .ok(json!({"method": "puppet.add", "params": {"account": other}}))
        .await;
    assert!(puppet.get("health").is_none(), "{puppet}");
    let puppet_id = puppet["id"].as_u64().unwrap();
    // A new puppet may still be settling onto the ground, and trvd refuses a jump in the air:
    // ask again until it has landed.
    let jump = json!({"method": "puppet.act",
                      "params": {"puppet": puppet_id, "action": {"kind": "jump"}}});
    let mut answer = browser.call(jump.clone()).await.json();
    for _ in 0..50 {
        if answer["error"]["message"] != json!("the puppet is in the air") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        answer = browser.call(jump.clone()).await.json();
    }
    assert_eq!(answer["ok"], json!(true), "{jump}: {answer}");
    let acted = answer["result"].clone();
    assert_eq!(acted["id"], json!(puppet_id));
    browser
        .ok(json!({"method": "puppet.remove", "params": {"puppet": puppet_id}, "confirmed": true}))
        .await;

    // trvd's refusals come back as they are; the GUI's own checks first.
    let unknown = browser
        .call(json!({"method": "world.tp", "params": {"account": id, "world": "nowhere"}}))
        .await;
    assert_eq!(unknown.status, 200);
    let reply = unknown.json();
    assert_eq!(reply["ok"], json!(false));
    assert_eq!(reply["error"]["category"], json!("not found"), "{reply}");
    let invalid = browser
        .call(json!({"method": "inventory.grant",
                     "params": {"account": id, "prefab": POTION, "count": 0}}))
        .await;
    assert_eq!(invalid.status, 400);
    assert_eq!(invalid.json()["error"]["category"], json!("invalid params"));

    // Every change was audited by trvd, as trvctl's are.
    let audit = browser
        .ok(json!({"method": "audit.tail", "params": {"n": 50}}))
        .await;
    let actions: Vec<&str> = audit
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["action"].as_str())
        .collect();
    for action in ["inventory.grant", "world.tp", "mob.spawn", "mob.despawn"] {
        assert!(actions.contains(&action), "{action} in {actions:?}");
    }

    player.close().await;
    stop.send(()).unwrap();
    serving.await.unwrap();
    tokio::time::timeout(Duration::from_secs(10), server.shutdown())
        .await
        .expect("trvd stops");
}

#[tokio::test]
async fn without_trvd_a_call_says_the_socket_cannot_be_reached() {
    let sock_dir = short_tempdir();
    let gui = Gui::bind(Settings {
        socket: sock_dir.path().join("absent.sock"),
        listen: "127.0.0.1:0".parse().unwrap(),
        allow_remote: false,
    })
    .await
    .unwrap();
    let browser = Browser {
        addr: gui.local_addr(),
        host: format!("localhost:{}", gui.local_addr().port()),
        token: gui.token().as_str().to_owned(),
    };
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let serving = tokio::spawn(gui.serve_until(async {
        let _ = stopped.await;
    }));
    let answer = browser.call(json!({"method": "status"})).await;
    assert_eq!(answer.status, 502);
    let reply = answer.json();
    assert_eq!(reply["ok"], json!(false));
    assert!(
        reply["error"]["message"]
            .as_str()
            .unwrap()
            .contains("cannot connect"),
        "{reply}"
    );
    stop.send(()).unwrap();
    serving.await.unwrap();
}

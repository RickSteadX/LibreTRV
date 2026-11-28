//! trvd's login endpoint in libre mode: the sign-up page and the client's `/auth/v1_2`.

mod support;

use std::net::SocketAddr;

use libretrv_client::TestIdentity;
use libretrv_codec::{LocalTicket, verify_signed_ticket};
use libretrv_store::auth::{CodeKind, NewCode, digest};
use libretrv_store::{Actor, LIBRE_ID_BASE, Store};
use support::e2e::{config_for, login_with};
use support::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const TICKET_KEY: [u8; libretrv_codec::SIGNING_KEY_LEN] = [9; libretrv_codec::SIGNING_KEY_LEN];

/// An answer: its status, headers (names in lower case) and body.
struct Answer {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl Answer {
    fn header(&self, name: &str) -> Option<&str> {
        let found = self.headers.iter().find(|(key, _)| key == name);
        found.map(|(_, value)| value.as_str())
    }
}

/// Posts `body` form-encoded to `path`, as the client's login window does.
async fn post(addr: SocketAddr, path: &str, body: &str) -> Answer {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/x-www-form-urlencoded\r\n\
         Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut text = String::new();
    stream.read_to_string(&mut text).await.unwrap();
    let (head, body) = text.split_once("\r\n\r\n").unwrap();
    let mut lines = head.split("\r\n");
    let status = lines.next().unwrap()[9..12].parse().unwrap();
    let headers = lines
        .filter_map(|line| line.split_once(": "))
        .map(|(name, value)| (name.to_ascii_lowercase(), value.to_owned()))
        .collect();
    Answer {
        status,
        headers,
        body: body.to_owned(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_login_endpoint_speaks_the_clients_contract() {
    let prepare: Prepare = Box::new(|store| {
        let invite = NewCode {
            kind: CodeKind::Invite,
            code: digest("7KQ2M9XD4RTV8WZ1"),
            account: None,
            uses: 1,
            expires_at: None,
            note: None,
        };
        store.auth().create_code(Actor::server(), &invite).unwrap();
    });
    let harness = Harness::start_with(Options {
        auth: Some(libretrvd::AuthSettings::libre(&TICKET_KEY)),
        prepare: Some(prepare),
        ..Options::default()
    })
    .await;
    let endpoint = harness.auth_addr();

    // Sign-up with the invite as typed (lower case, spaces, an L for a 1); the password holds
    // the form's specials.
    let password = "p%26ss%2Bw0rd+1";
    let form =
        format!("code=7kq2+m9xd+4rtv+8wzl&login=Newbie&password={password}&password2={password}");
    let signed_up = post(endpoint, "/register", &form).await;
    assert_eq!(signed_up.status, 200, "{}", signed_up.body);
    assert!(signed_up.body.contains("Your account is made"));

    // The login window's post: a ticket trvd signed, its email the login name, bound to the
    // asker's address, that logs in to a world.
    let login = format!("username=newbie&password={password}&channel=131");
    let answer = post(endpoint, "/auth/v1_2", &login).await;
    assert_eq!(answer.status, 200);
    let ticket = LocalTicket::from_text(&answer.body).unwrap();
    let (xml, signature) = (ticket.xml().expose(), ticket.signature().expose());
    let identity = verify_signed_ticket(xml, signature, &TICKET_KEY).unwrap();
    assert_eq!(identity.account_id, LIBRE_ID_BASE + 1);
    assert_eq!(identity.email.expose(), "Newbie");
    assert_eq!(identity.ip_address.as_deref(), Some("127.0.0.1"));
    let player = TestIdentity::issued(&answer.body).unwrap();
    drop(login_with(harness.as_addr(), config_for(player)).await);

    // A wrong password: 401 and LOGIN_FAILED, counted. Past five a minute the address is refused
    // without a check, the right password too, and the account's count stays.
    let wrong = "username=Newbie&password=wrong-horse&channel=131";
    for _ in 0..5 {
        let refused = post(endpoint, "/auth/v1_2", wrong).await;
        assert_eq!(refused.status, 401);
        assert_eq!(refused.header("x-trionworlds-error"), Some("LOGIN_FAILED"));
    }
    let right = post(endpoint, "/auth/v1_2", &login).await;
    assert_eq!(right.status, 401, "the address is past its limit");
    let mut reader = Store::open(&harness.db_path).unwrap();
    assert_eq!(reader.auth().login("Newbie").unwrap().unwrap().failures, 5);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_invite_is_spent_once_and_audited() {
    use libretrv_admin::results::{
        AccountSummary, AuditEntry, AuthStatus, CodeIssued, PendingLogin,
    };
    use libretrv_admin::{
        AccountRef, AllowPendingParams, AuditTailParams, AuthSignupParams, InviteCreateParams,
        PendingToken, Request, SetupCodeParams, SignupMode,
    };

    let mut harness = Harness::start_with(Options {
        auth: Some(libretrvd::AuthSettings::libre(&TICKET_KEY)),
        ..Options::default()
    })
    .await;
    let endpoint = harness.auth_addr();
    let mut admin = harness.admin().await;
    let sign_up = |code: &str, login: &str| {
        format!("code={code}&login={login}&password=correct+horse&password2=correct+horse")
    };

    // An invite of one use takes one sign-up.
    let invite: CodeIssued = admin
        .call_as(&Request::InviteCreate(InviteCreateParams {
            uses: 1,
            days: Some(7),
            note: Some("a friend".into()),
        }))
        .await
        .unwrap();
    let first = post(endpoint, "/register", &sign_up(&invite.code, "First")).await;
    assert_eq!(first.status, 200, "{}", first.body);
    let again = post(endpoint, "/register", &sign_up(&invite.code, "Second")).await;
    assert_eq!(again.status, 400);
    assert!(again.body.contains("the code is not valid"));

    // Open sign-up with approval: a sign-up waits, its right password tells the player so, and
    // allow-pending lets it in.
    let status: AuthStatus = admin
        .call_as(&Request::AuthSignup(AuthSignupParams {
            mode: Some(SignupMode::Open),
            approval: Some(true),
        }))
        .await
        .unwrap();
    assert_eq!((status.signup.as_str(), status.approval), ("open", true));
    let waiting = post(endpoint, "/register", &sign_up("", "Waiting")).await;
    assert!(waiting.body.contains("waits for the admin's approval"));
    let login = "username=Waiting&password=correct+horse&channel=131";
    let held = post(endpoint, "/auth/v1_2", login).await;
    assert_eq!(held.status, 200);
    assert!(
        held.body
            .contains("<accountStatus>SUSPENDED</accountStatus>")
    );
    let pending: Vec<PendingLogin> = admin.call_as(&Request::AccountPending).await.unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].token, "signup-2");
    assert_eq!(pending[0].display_name.as_deref(), Some("Waiting"));
    let _: AccountSummary = admin
        .call_as(&Request::AccountAllowPending(AllowPendingParams {
            token: PendingToken::new("signup-2").unwrap(),
            display_name: None,
        }))
        .await
        .unwrap();
    let let_in = post(endpoint, "/auth/v1_2", login).await;
    assert!(
        let_in
            .body
            .contains("<accountStatus>ACTIVE</accountStatus>")
    );

    // A Glyph-era account's setup code sets its login; it keeps its client id.
    let veteran = harness.allow_and_skip(900_000_000_000_301, "Veteran").await;
    let setup: CodeIssued = admin
        .call_as(&Request::AccountSetupCode(SetupCodeParams {
            account: AccountRef::Id(libretrv_admin::AccountId(veteran)),
            days: None,
        }))
        .await
        .unwrap();
    let set = post(endpoint, "/register", &sign_up(&setup.code, "OldHand")).await;
    assert!(set.body.contains("Your login is set"), "{}", set.body);
    let accounts: Vec<AccountSummary> = admin.call_as(&Request::AccountList).await.unwrap();
    let veteran = accounts
        .iter()
        .find(|account| account.id.0 == veteran)
        .unwrap();
    assert_eq!(veteran.login.as_deref(), Some("OldHand"));
    assert_eq!(veteran.masked_glyph_id, "***301");

    // Each change is audited, and the switch outlives a restart.
    let audit: Vec<AuditEntry> = admin
        .call_as(&Request::AuditTail(AuditTailParams {
            n: 50,
            action_prefix: None,
        }))
        .await
        .unwrap();
    let actions: Vec<&str> = audit.iter().map(|entry| entry.action.as_str()).collect();
    for action in [
        "invite.create",
        "auth.signup",
        "auth.signup_mode",
        "auth.approve",
        "account.setup_code",
        "auth.setup",
    ] {
        assert!(actions.contains(&action), "{action} not in {actions:?}");
    }
    drop(admin);
    harness.restart().await;
    let mut admin = harness.admin().await;
    let status: AuthStatus = admin.call_as(&Request::AuthStatus).await.unwrap();
    assert_eq!((status.signup.as_str(), status.approval), ("open", true));
    assert_eq!(status.logins, 3);
}

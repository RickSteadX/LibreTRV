//! trvd's login endpoint in libre mode: the client's `/auth/v1_2`, sign-up by first login, and
//! the account page.

mod support;

use libretrv_client::TestIdentity;
use libretrv_codec::{LocalTicket, verify_signed_ticket};
use libretrv_store::auth::{CodeKind, NewCode, digest};
use libretrv_store::{Actor, LIBRE_ID_BASE, Store};
use support::e2e::{config_for, login_with};
use support::web::{get, post};
use support::*;

const TICKET_KEY: [u8; libretrv_codec::SIGNING_KEY_LEN] = [9; libretrv_codec::SIGNING_KEY_LEN];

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
            inviter: None,
            claim: None,
        };
        store.auth().create_code(Actor::server(), &invite).unwrap();
    });
    let harness = Harness::start_with(Options {
        auth: Some(libretrvd::AuthSettings::libre(&TICKET_KEY).with_web_signup()),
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
    // A signed-up account names itself at its first login (crate::auth's name stage).
    let mut player = config_for(TestIdentity::issued(&answer.body).unwrap());
    player.names = vec!["Newbie".to_owned()];
    drop(login_with(harness.as_addr(), player).await);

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
        auth: Some(libretrvd::AuthSettings::libre(&TICKET_KEY).with_web_signup()),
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
            inviter: None,
        }))
        .await
        .unwrap();
    let first = post(endpoint, "/register", &sign_up(&invite.code, "First")).await;
    assert_eq!(first.status, 200, "{}", first.body);
    let again = post(endpoint, "/register", &sign_up(&invite.code, "Second")).await;
    assert_eq!(again.status, 400);
    assert!(again.body.contains("the code is not valid"));

    // Open sign-up with approval: a sign-up waits, its right password gets a ticket whose AS login
    // waits in the pending queue (crate::signup), and allow-pending lets it in.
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
    assert!(held.body.contains("<accountStatus>ACTIVE</accountStatus>"));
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_name_and_password_begin_a_sign_up_that_lapses_and_frees_its_name() {
    use libretrv_admin::results::AuthStatus;
    use libretrv_admin::{AuthSignupParams, Request, SignupMode};

    let harness = Harness::start_with(Options {
        auth: Some(libretrvd::AuthSettings::libre(&TICKET_KEY)),
        ..Options::default()
    })
    .await;
    let endpoint = harness.auth_addr();
    let login =
        |name: &str, password: &str| format!("username={name}&password={password}&channel=131");

    // By invite (the default), a name trvd does not know begins a sign-up: a ticket for a new
    // account whose login is provisional and whose profile holds nothing.
    let begun = post(endpoint, "/auth/v1_2", &login("Newbie", "correct+horse")).await;
    assert_eq!(begun.status, 200);
    let ticket = LocalTicket::from_text(&begun.body).unwrap();
    let (xml, signature) = (ticket.xml().expose(), ticket.signature().expose());
    let identity = verify_signed_ticket(xml, signature, &TICKET_KEY).unwrap();
    assert_eq!(identity.account_id, LIBRE_ID_BASE + 1);
    let mut reader = Store::open(&harness.db_path).unwrap();
    let held = reader.auth().login("newbie").unwrap().unwrap();
    assert!(held.is_provisional());
    assert!(libretrv_world::new_start::is_fresh(&mut reader, held.account).unwrap());

    // The name is held: another password is a wrong one, the right one gets a ticket again.
    let other = post(endpoint, "/auth/v1_2", &login("newbie", "other+horse")).await;
    assert_eq!(other.status, 401);
    let again = post(endpoint, "/auth/v1_2", &login("Newbie", "correct+horse")).await;
    assert_eq!(again.status, 200);

    // Past auth.signup_window it lapses, its account and tickets with it: the name is free.
    let later = time::OffsetDateTime::now_utc() + time::Duration::minutes(16);
    assert_eq!(reader.auth().purge_provisional(later).unwrap(), 1);
    assert!(reader.accounts().get(held.account).unwrap().is_none());
    let anew = post(endpoint, "/auth/v1_2", &login("Newbie", "another+horse")).await;
    assert_eq!(anew.status, 200);

    // With sign-up off, a name trvd does not know is a wrong password.
    let mut admin = harness.admin().await;
    let _: AuthStatus = admin
        .call_as(&Request::AuthSignup(AuthSignupParams {
            mode: Some(SignupMode::Off),
            approval: None,
        }))
        .await
        .unwrap();
    let off = post(endpoint, "/auth/v1_2", &login("Stranger", "correct+horse")).await;
    assert_eq!(off.status, 401);
    assert_eq!(off.header("x-trionworlds-error"), Some("LOGIN_FAILED"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_page_signs_up_only_when_asked_and_a_reset_code_sets_a_new_password() {
    use argon2::PasswordHasher;
    use libretrv_admin::results::CodeIssued;
    use libretrv_admin::{AccountId, AccountRef, Request, SetupCodeParams};
    use libretrv_client::Event;
    use libretrv_store::auth::{Admission, SignUp};

    // A whole account with its name and its first password.
    let prepare: Prepare = Box::new(|store| {
        let hash = argon2::Argon2::default()
            .hash_password_with_salt(b"old horse 1", &[7; 16])
            .unwrap()
            .to_string();
        let open = Admission {
            open: true,
            invites: true,
            approval: false,
        };
        let sign_up = SignUp {
            login_name: "Newbie",
            password_hash: &hash,
            code: None,
            admission: open,
        };
        let made = store.auth().sign_up(Actor::server(), &sign_up).unwrap();
        let named = store
            .accounts()
            .choose_name(Actor::server(), made.account(), "Newbie");
        named.unwrap().unwrap();
    });
    let harness = Harness::start_with(Options {
        auth: Some(libretrvd::AuthSettings::libre(&TICKET_KEY)),
        prepare: Some(prepare),
        ..Options::default()
    })
    .await;
    let endpoint = harness.auth_addr();

    // auth.web_signup is off by default: the page has the password form and no sign-up.
    let page = get(endpoint, "/").await;
    assert_eq!(page.status, 200);
    assert!(page.body.contains("action=\"/password\""));
    assert!(!page.body.contains("action=\"/register\""));
    let form = "code=&login=Other&password=correct+horse&password2=correct+horse";
    assert_eq!(post(endpoint, "/register", form).await.status, 404);

    // `trvctl account password-reset`: with its code live, the login name and a new password get
    // a ticket whose login waits for the code in the name box, which sets the new password.
    let mut admin = harness.admin().await;
    let reset: CodeIssued = admin
        .call_as(&Request::AccountSetupCode(SetupCodeParams {
            account: AccountRef::Id(AccountId(1)),
            days: Some(1),
        }))
        .await
        .unwrap();
    let new = "username=Newbie&password=new+horse+2&channel=131";
    let asked = post(endpoint, "/auth/v1_2", new).await;
    assert_eq!(asked.status, 200);
    let mut config = config_for(TestIdentity::issued(&asked.body).unwrap());
    config.names = vec![reset.code.replace('-', ""), "spare".to_owned()];
    let mut player = login_with(harness.as_addr(), config).await;
    let mut events = Vec::new();
    while let Ok(Some(event)) = player.poll_event(tokio::time::Instant::now()).await {
        if matches!(event, Event::NameRefused { .. } | Event::NameAccepted) {
            events.push(event);
        }
    }
    assert_eq!(
        events,
        [Event::NameRefused { code: 1 }, Event::NameAccepted],
        "the box's text, then the code taken"
    );
    player.close().await;
    let again = post(endpoint, "/auth/v1_2", new).await;
    assert!(again.body.contains("<accountStatus>ACTIVE</accountStatus>"));
    let old = "username=Newbie&password=old+horse+1&channel=131";
    assert_eq!(post(endpoint, "/auth/v1_2", old).await.status, 401);
}

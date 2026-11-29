//! The account page: one HTML page, no script, the password change form, the sign-up form (sign
//! up or set a login with a code) only with `auth.web_signup`, and a line of what the last form
//! did.

use libretrv_admin::http::Response;

use crate::identity::SignUpRules;

/// The policy of the page: inline style, forms to this server, nothing else.
const PAGE_POLICY: &str = "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; \
     base-uri 'none'; frame-ancestors 'none'";

/// What the last form did, shown above the forms.
pub(crate) enum Notice<'a> {
    None,
    Done(&'a str),
    Refused(&'a str),
}

/// The sign-up form under `rules`.
fn sign_up_form(rules: SignUpRules) -> String {
    let code = if rules.open() {
        "Sign-up is open: leave the code empty, or type a setup code your admin gave you."
    } else {
        "Sign-up needs a code: an invite, or a setup code for an account you already have."
    };
    let wait = if rules.approval {
        " A new account waits for the admin's approval before it logs in."
    } else {
        ""
    };
    format!(
        "<form method=\"post\" action=\"/register\"><h2>Sign up</h2><p>{code}{wait}</p>\
<label for=\"code\">Code</label><input id=\"code\" name=\"code\" autocomplete=\"off\">\
<label for=\"login\">Login name (3 to 24 letters, digits, _ - .; private, never shown in game)</label>\
<input id=\"login\" name=\"login\" autocomplete=\"username\" required>\
<label for=\"password\">Password (8 to 128 characters)</label>\
<input id=\"password\" name=\"password\" type=\"password\" autocomplete=\"new-password\" required>\
<label for=\"password2\">Password again</label>\
<input id=\"password2\" name=\"password2\" type=\"password\" autocomplete=\"new-password\" required>\
<button>Sign up</button></form>"
    )
}

/// The page with `notice`, as answer `status`; with the sign-up form under `form`'s rules.
pub(crate) fn page(status: u16, form: Option<SignUpRules>, notice: &Notice<'_>) -> Response {
    let sign_up = form.map(sign_up_form).unwrap_or_default();
    let notice = match notice {
        Notice::None => String::new(),
        Notice::Done(text) => format!("<p class=\"done\">{}</p>", escape(text)),
        Notice::Refused(text) => format!("<p class=\"refused\">{}</p>", escape(text)),
    };
    let body = format!(
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">\
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
<title>LibreTRV account</title><style>\
body{{font:16px/1.5 system-ui,sans-serif;max-width:34em;margin:2em auto;padding:0 1em;color:#222;background:#fafafa}}\
form{{background:#fff;border:1px solid #ddd;border-radius:6px;padding:1em;margin:1em 0}}\
label{{display:block;margin:.5em 0 .1em}}input{{width:100%;padding:.4em;box-sizing:border-box}}\
button{{margin-top:1em;padding:.5em 1.2em}}.done{{color:#155724}}.refused{{color:#a00}}\
@media (prefers-color-scheme:dark){{body{{color:#ddd;background:#181818}}form{{background:#222;border-color:#444}}}}\
</style></head><body><h1>LibreTRV account</h1>{notice}\
<p>New here? Start TRV from the LibreTRV launch kit your admin gave you. At your first login, \
type a new login name (3 to 24 letters, digits, _ - .) and password (8 or more characters) in \
the game's login window, then your invite code in the box that opens. Your name in game is chosen \
there next.</p>{sign_up}\
<form method=\"post\" action=\"/password\"><h2>Change your password</h2>\
<label for=\"plogin\">Login name</label><input id=\"plogin\" name=\"login\" autocomplete=\"username\" required>\
<label for=\"old\">Password</label>\
<input id=\"old\" name=\"password\" type=\"password\" autocomplete=\"current-password\" required>\
<label for=\"new\">New password</label>\
<input id=\"new\" name=\"new_password\" type=\"password\" autocomplete=\"new-password\" required>\
<label for=\"new2\">New password again</label>\
<input id=\"new2\" name=\"new_password2\" type=\"password\" autocomplete=\"new-password\" required>\
<button>Change it</button></form>\
<p>Forgot your password? Ask your admin for a reset code, then log in with your login name and a \
new password, and type the code in the box that opens.</p>\
</body></html>\n"
    );
    Response::new(status, "text/html; charset=utf-8", body).with_policy(PAGE_POLICY)
}

/// `text` with the five HTML specials escaped.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

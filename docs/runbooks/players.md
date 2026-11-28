# Playing on a LibreTRV server (auth.mode libre)

A LibreTRV server with `auth.mode: libre` is its own account service. You sign up on its page,
start TRV from its launch kit and log in in the game's own login window. Glyph, a hosts-file
redirect and administrator rights are not needed. Glyph stays installed for patching and for
official play, which the kit does not touch.

## Players

1. Get the kit and an invite code from the server's admin. Skip the code if the admin opened
   sign-up. An account from before the switch gets a setup code instead: it keeps your profile.
2. Open the server's page (the kit's `AUTH_URL`) and sign up with the code, a login name and a
   password. Your login name is private and nobody sees it in game; you choose your name in game
   at your first login. If the admin approves each sign-up, wait for that.
3. Start TRV with the kit:
   - Windows: double-click `libre-launch.bat`.
   - Linux (Steam's Proton): run `./libre-launch.sh`.

   The first start asks for the folder holding `Trove_x64.exe` (`Games/Trove/Live`) if it cannot
   find it, and remembers it.
4. Log in with your login name and password in the game's window. Next time the window fills in
   your name.

What the game shows:

- **"Failed to connect to auth server"**: the name or the password is wrong. The game shows only
  this, also when the server is down, or when your address tried too many wrong passwords this
  minute or your login is locked for 15 minutes after ten wrong ones in a row. RETRY clears the
  form; CANCEL quits the game.
- **"You are not authorized to play this game"** under the form: the password is right, but the
  admin has not approved the account yet, or has denied it.
- **"The server encountered a problem while logging you in. Please try again."**: the server
  refused the ticket, for example after 12 hours or after a password change. Quit and start the
  game from the kit again.

To change your password, use the page's second form. It logs you out everywhere.

## Admins

1. `trvd auth init` writes the ticket signing key and the key exchange's RSA key into
   `auth.secrets_dir`. Run it as trvd's user.
2. In trvd.yaml:
   - `auth.mode: libre`;
   - `listen.auth: [127.0.0.1:8791]`;
   - `auth.public_url: https://<host>`;
   - `auth.trusted_proxies: [127.0.0.1/32]` when a proxy fronts it.

   Put HTTPS in front of it with Caddy (`reverse_proxy 127.0.0.1:8791`) or `tailscale serve`.
   The client checks that the certificate names the host and nothing more. A certificate you make
   yourself must carry the host's name or IP in its subjectAltName (OBSERVED, spike S0).
3. `trvd auth kit --out DIR` writes the kit: the two scripts, `libre-server.cfg` and, once the key
   exchange's key exists, `server.pem`. Hand the folder to your players.
4. Sign-up: `trvctl invite create --uses N --days D`. To let anyone in, set `trvctl auth signup
   open` or `auth.signup: open`. To hold each sign-up for your approval, add `--approval on` or
   set `auth.approval: true`.
5. Accounts from before the switch keep their profiles: `trvctl account setup-code <account>`
   gives a one-use code that sets their login. Glyph tickets stop working once `auth.mode` is
   libre.

Without the hosts block, a crash report from the game goes to Trion's crash server
(`debug.triongames.com`), with the LibreTRV account id as its user id (FACT, `FUN_140447d90`). A
player who minds can keep that one name in the hosts file. Starting the retail exe, with its
anti-cheat, from the kit rather than from Glyph is not yet checked on a real Windows machine.

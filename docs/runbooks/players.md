# Playing on a LibreTRV server (auth.mode libre)

A LibreTRV server with `auth.mode: libre` runs its own account service. You start TRV from the
server's launch kit and log in through the game's usual login window; your first login signs you up.
You do not need Glyph, a hosts-file redirect or administrator rights. Glyph stays installed for
patching and for official play, and the kit does not touch it.

## Players

**First login: type a new username and password, then your invite code in the box.**

1. Get the kit and an invite code from the server's admin. Skip the code if the admin opened
   sign-up. An account from before the switch gets a setup code instead: it keeps your profile.
2. Start TRV with the kit:
   - Windows: double-click `libre-launch.bat`.
   - Linux (Steam's Proton): run `./libre-launch.sh`.

   The first start asks for the folder holding `Trove_x64.exe` (`Games/Trove/Live`) if it cannot
   find it, and remembers it.
3. In the game's login window type a new username (3 to 24 letters, digits, `_`, `-` or `.`)
   and a password (8 characters or more). The username is private: nobody sees it in game.
4. A box opens, asking "What would you like to be called?", with a note over it: "Welcome! Type
   the code you were given in this box." Type your code there (the box takes letters and digits
   only; leave out the dash) and press OK. A wrong code says so and the box stays; the fifth
   wrong one ends the login, and logging in again gives five more tries.
5. The box then says "Invite accepted! Now type the name you want in game." Type the name others
   will see in game (3 to 19 letters, digits or `_`). You then start in the tutorial. With open sign-up there is no code:
   the box asks for your name at once. If the admin approves each sign-up, the loading screen
   shows "Waiting for Session" after the code until the admin does; the box then asks your name.
6. You have 15 minutes from the first LOGIN to finish this; after that the username is free
   again and you start over. Next time, the window fills in your username: type your password
   and you are in.

With a setup code (an account from before the switch) the box takes the setup code, and you go
in as your old account, with its name and profile; your username and password are the ones you
just typed.

**Forgot your password?** Ask the admin for a reset code. Log in with your username and a new
password; the box asks for the reset code, and once you type it the new password is yours.

What the game shows:

- "Failed to connect to auth server": the password is wrong, or the username is taken by
  someone else, or does not fit the rules above. The game shows only this, also when the server
  is down, or when your address tried too many wrong passwords this minute or your login is
  locked for 15 minutes after ten wrong ones in a row. RETRY clears the form; CANCEL quits the
  game.
- "You are not authorized to play this game" under the form: the password is right, but the
  admin has denied the account.
- "The server encountered a problem while logging you in. Please try again.": the server
  refused the ticket, for example after 12 hours, after a password change or after a sign-up
  that took too long. Quit and start the game from the kit again.

To change your password, use the server's page (the kit's `AUTH_URL`). It logs you out
everywhere.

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
   yourself must carry the host's name or IP in its subjectAltName (tested with the real client).
3. `trvd auth kit --out DIR` writes the kit: the two scripts, `libre-server.cfg` and, once the key
   exchange's key exists, `server.pem`. Hand the folder to your players.
4. Sign-up: `trvctl invite create --uses N --days D`; hand the code to the player (`--inviter
   ACCOUNT` counts its sign-ups toward that player's Refer-A-Friend badge). To let anyone
   in, set `trvctl auth signup open` or `auth.signup: open`; `off` lets nobody new in. To hold
   each sign-up for your approval, add `--approval on` or set `auth.approval: true`; it shows in
   `trvctl account pending` as `signup-<id>`. A sign-up not finished within
   `auth.signup_window` (15 minutes) lapses and frees its username; `trvctl account list` shows
   one in progress as "(signing up)". trvd's web page shows a sign-up form only with
   `auth.web_signup: true`.
5. Accounts from before the switch keep their profiles: `trvctl account setup-code <account>`
   gives a one-use code that the player types in the box after a new username and password.
   `trvctl account password-reset <account>` gives the same kind of code for a forgotten
   password (one day by default). Glyph tickets stop working once `auth.mode` is libre.

Without the hosts block, a crash report from the game goes to Trion's crash server
(`debug.triongames.com`), with the LibreTRV account id as its user id (`FUN_140447d90`). A
player who minds can keep that one name in the hosts file. Starting the retail exe, with its
anti-cheat, from the kit rather than from Glyph is not yet checked on a real Windows machine.

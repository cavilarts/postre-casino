# Accounts and wallet: implementation checklist

Optional sign-in (Google, Discord, GitHub) with a play-money wallet for members.
Guests keep playing exactly as today. Tick each box (`- [x]`) as it lands.

## Decisions

- **Play money only.** Wallet chips are free game chips: no purchase, no cash-out.
- **Providers:** Google (OIDC), Discord and GitHub (OAuth2 + profile fetch).
- **Split tables.** *Casual* tables: anyone sits with free chips, nothing is
  persisted. *Wallet* tables: only signed-in members sit, buying in from their
  wallet; guests can watch and chat. This stops guests farming free chips into
  a member's wallet.
- **Hosting:** public HTTPS domain. Callback URLs are
  `https://<domain>/auth/{google,discord,github}/callback`.
- **Guest-only fallback:** with no provider configured the server behaves as it
  does today.

## Phase 1: Persistence (no visible change)

- [ ] Add `sqlx` (SQLite, tokio runtime, migrate feature) to `backend/Cargo.toml`
- [ ] Create `backend/migrations/` with an initial (empty or placeholder) migration
- [ ] Read `DATABASE_URL` (default `sqlite://poker.db?mode=rwc`) and open a pool at startup
- [ ] Run migrations at startup; fail fast with a clear error if they can't run
- [ ] Add the pool to `AppState`
- [ ] Add `poker.db*` to `.gitignore`
- [ ] Make tests use an in-memory / temporary database
- [ ] CI: build and test with migrations applied
- [ ] README: document `DATABASE_URL`

## Phase 2: Accounts (no money yet)

### Schema
- [ ] `users` table: id (uuid), display name, saved `Look` (JSON), created_at
- [ ] `identities` table: provider, provider subject, user_id; unique on (provider, subject)
- [ ] `sessions` table: id (random token, stored hashed), user_id, created_at, expires_at
- [ ] Periodic cleanup of expired sessions

### Configuration
- [ ] `PUBLIC_URL` env var (used to build callback URLs and check `Origin`)
- [ ] `GOOGLE_CLIENT_ID` / `GOOGLE_CLIENT_SECRET`
- [ ] `DISCORD_CLIENT_ID` / `DISCORD_CLIENT_SECRET`
- [ ] `GITHUB_CLIENT_ID` / `GITHUB_CLIENT_SECRET`
- [ ] Providers without credentials are disabled; with none, run guest-only
- [ ] README: document the new env vars and how to register each app

### Login flow
- [ ] `GET /auth/{provider}/login`: redirect with `state` and PKCE, stored in a short-lived cookie
- [ ] `GET /auth/{provider}/callback`: verify `state`, exchange code, fetch identity
- [ ] Google via `openidconnect` (verify ID token)
- [ ] Discord via `oauth2` + `/users/@me`
- [ ] GitHub via `oauth2` + `/user`
- [ ] First login creates the user; later logins find it through `identities`
- [ ] Session cookie: `HttpOnly; Secure; SameSite=Lax; Path=/`
- [ ] `POST /auth/logout`: delete the session and clear the cookie
- [ ] `GET /api/me`: current user (name, look, providers) or 401
- [ ] `GET /api/auth/providers`: which providers are enabled (for the UI)
- [ ] `PATCH /api/me`: update display name and `Look` (validated as today)
- [ ] Rate-limit the auth routes per client

### WebSocket identity
- [ ] Check the `Origin` header on `/ws/{code}` against `PUBLIC_URL` (blocks cross-site WebSocket hijacking)
- [ ] A valid session cookie makes the player id `user:<uuid>`; ignore `?player=`
- [ ] Signed-in name comes from the account, not `?name=`
- [ ] Reject guest ids starting with `user:` (same as `bot:`)
- [ ] Tests: guest connect, signed-in connect, spoofed `user:` id, bad Origin

### Frontend
- [ ] Fetch `/api/me` and `/api/auth/providers` on load
- [ ] "Sign in with Google / Discord / GitHub" buttons on JoinGate and Lobby
- [ ] Account menu (name, avatar, sign out)
- [ ] Signed-in players load name and `Look` from the account; edits save via `PATCH /api/me`
- [ ] Guests keep the current `localStorage` flow unchanged
- [ ] Typecheck and tests pass

## Phase 3: Wallet tables

### Schema
- [ ] `ledger` table: id, user_id, amount (signed), kind (`grant`, `buy_in`, `cash_out`, `daily_bonus`, `refund`), table code, created_at
- [ ] Balance kept consistent with the ledger (sum, or cached column updated in the same transaction)
- [ ] `seat_escrow` table: user_id, table code, seat, buy-in, last checkpoint stack, open/closed

### Wallet basics
- [ ] One-time starting grant on account creation (e.g. 10,000)
- [ ] `GET /api/wallet`: balance and recent ledger entries
- [ ] Show the balance in the account menu

### Table kind
- [ ] Add `kind: Casual | Wallet` to `TableConfig` and `TableSummary`
- [ ] Wallet tables have a min/max buy-in; validate it in `validate_config`
- [ ] Create-table form: choose kind and buy-in range
- [ ] Lobby shows the table kind
- [ ] Guests can't sit at wallet tables (clear message); they can still watch and chat
- [ ] Bots are allowed only at casual tables (or bot chips never touch wallets)

### Chip flow
- [ ] `Seat` gets `account: Option<UserId>`
- [ ] `Table::sit` takes the stack amount instead of always using `config.buy_in`
- [ ] Sit: in one DB transaction, debit the wallet and open the escrow, then seat; refund if seating fails
- [ ] Reject sitting when the balance is below the chosen buy-in
- [ ] The table emits cash-out events (stand, leave, seat timeout, idle table removal)
- [ ] A background task drains cash-out events: credit the wallet and close the escrow
- [ ] Save each wallet seat's stack to the escrow at the end of every hand
- [ ] Startup: refund every open escrow at its last saved stack

### Tests
- [ ] Chips in equal chips out over full hands (ledger sum plus table stacks stays constant)
- [ ] A failed seat is refunded
- [ ] Not enough balance means you can't sit
- [ ] Simulated crash mid-session refunds at the last saved stack
- [ ] Idle table removal cashes everyone out

## Phase 4: Perks

- [ ] Daily top-up when the balance is below a floor (one claim per day)
- [ ] Lifetime stats (hands played, won, biggest pot)
- [ ] Hand history for members
- [ ] Link more providers to one account from the account menu
- [ ] Leaderboard (optional)

## Release hardening

- [ ] `Origin` check shipped with Phase 2 at the latest
- [ ] Session tokens random (≥ 128 bits) and stored hashed
- [ ] Update the README "Security notes" for signed-in vs guest seats
- [ ] Back up the SQLite file on the host

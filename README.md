# Ecnanib

AI cryptocurrency trading agents. The requirements are in [SRS.md](SRS.md).

Ecnanib is one application. The same binary serves the web interface, runs the
agents and schedules their decision cycles. Its only backing service is one
PostgreSQL database.

## Service model

Ecnanib is a hosted service. The operator runs this application, and users
reach it with a browser. There is no client, extension or app to install.

- **Free.** The service has no payment, plan or billing function. Users pay
  their AI providers and Binance themselves, through the keys they supply.
  The operator's `catalog_api_key` only lists models.
- **Individual accounts.** An account is one person. What a user owns
  belongs to their account, and nothing stands above an account: no tenant,
  organization or team.
- **Fair use.** `[limits]` sets how many agents an account may have, and how
  many of them may run at a time. The two values are the same for every
  account, Administrators included, and nothing raises them for one account.
  `limits.running_agents` is how many agents the service runs over all
  accounts: once as many run, one more is started or resumed when another
  pauses or stops. Set the three by what the host can carry: see
  [Performance](#performance). The home page shows them.

## Run it

You need Rust 1.94.1 or later and a PostgreSQL database.

```sh
cp config.example.toml config.toml
chmod 600 config.toml                # it holds secrets
cargo run                            # or: cargo run -- /path/to/config.toml
```

Before the first start, fill in these six settings, which the template
leaves blank:

| Setting | Value |
|---|---|
| `security.master_key` | The key that encrypts stored credentials. Generate it with `openssl rand -base64 32`. |
| `administrators.emails` | The email addresses of the Administrator accounts. |
| `administrators.sign_up_code` | What those accounts present to take the role. Generate it with `openssl rand -base64 24`. |
| `server.outbound_ips` | The public IP addresses that the service's outbound requests come from. Users restrict their Binance keys to them. |
| `legal.operator` | Who offers the service, as the terms of service and the privacy notice name them: a person or a company. |
| `legal.contact` | Where a user reaches the operator: an email address, or the `https` address of a page. |

`security.previous_master_key` stays empty. It is for
[changing the master key](#changing-the-master-key).

`legal.live_mode_open` stays `false` until the legal review is done. Until
then the agents of users trade on paper only: see
[Legal and disclosure](#legal-and-disclosure).

Only one instance runs against a database at a time. A second instance exits
at start-up.

Stop the service with SIGINT or SIGTERM, and give it the time to stop. In
production run it under a supervisor that starts it again when it exits: see
[Reliability](#reliability).

The service speaks plain HTTP, and only on its own host: `server.listen` is a
loopback address, and the service does not start on another. Browsers reach it
through [a proxy on the same host](#the-proxy) that terminates TLS.

The database starts empty. The service creates its schema at the first start
and upgrades it at later ones, so its database user must be allowed to create
tables.

## Configuration

`config.toml` is the one configuration file. It holds every setting, secrets
included, and is not in source control. There is no override file and no
secret vault.

- Every setting is required. The service checks the file at start-up and does
  not start on a missing or invalid setting. The message names the setting,
  never its value.
- The service does not start while an account other than the file's owner can
  access the file.
- A changed setting takes effect at the next start.
- The service reads no setting from environment variables, and no variable
  names an environment.

Some libraries apply an environment variable whatever the application tells
them. The service does not start while one of these is set: `PGHOSTADDR`,
`PGOPTIONS`, `PGSSLROOTCERT`, `PGSSLCERT`, `PGSSLKEY`, `SSL_CERT_FILE`,
`SSL_CERT_DIR` or `TOKIO_UNSTABLE_SHARDED_BLOCKING_QUEUE`.

## Accounts

A visitor signs up with an email address and a password, and is a User. The
service sends no email, so it never learns whether an address belongs to the
person who typed it. Two things follow:

- **Recovery code.** Sign-up shows a recovery code once. With the address and
  the code, a user resets a forgotten password. Without the code nobody can,
  the operator included. A signed-in user gets a new code in Settings.
- **Administrators.** An account is an Administrator when its address is in
  `administrators.emails` and it has presented `administrators.sign_up_code`,
  at sign-up or later in Settings. Being listed is not enough. An account
  whose address is no longer listed loses the role at the next start.

The rest:

- **Terms.** The sign-up form has a box that accepts the terms of service
  and the privacy notice, each a link away. No account is registered without
  it, and when the two were accepted is kept on the account and in the audit
  trail: see [Legal and disclosure](#legal-and-disclosure).
- **Passwords** have 12 to 128 characters and are stored as salted Argon2id
  hashes.
- **Sessions.** A sign-in lasts `accounts.session_days`. The browser holds a
  token in the cookie `__Host-session`, and the database holds only the
  token's SHA-256. Changing the password ends every other session, and
  resetting it ends them all.
- **HTTPS.** The service itself speaks HTTP, on its own host only: put it
  behind [a proxy on the same host](#the-proxy) that terminates TLS. The
  cookie is `Secure`, so a browser returns it over HTTPS only. To try the
  service out without TLS, use Chrome or Firefox at `http://localhost:8080`:
  they treat `localhost` as secure. Safari does not accept the cookie over
  plain HTTP, so nobody stays signed in there.
- **Lockout.** After `accounts.lockout_failures` failed attempts in a row, an
  account accepts none for `accounts.lockout_minutes`. A wrong password, a
  wrong recovery code and, in Settings, a wrong sign-up code all count.
- **Rate limits.** One client address sends so many sign-in, sign-up and
  password-reset forms within a while, whatever account they are for: see
  [Security](#security).
- **Deletion.** A user deletes their account in Settings. At once, its agents
  are stopped and its stored credentials, its address, its password and its
  sessions are destroyed. What it still owns is removed once
  `retention.deleted_accounts_days` have passed. The audit trail keeps its
  events with the number of the account, which names nobody once the account
  is gone.
- **Suspension.** An Administrator suspends an account, and reactivates it:
  see [Administration](#administration). Nobody signs in to a suspended
  account, and none of its agents runs.
- **Other sites.** A form that the page of another site makes the browser
  send is refused.

In code, a handler takes the signed-in user as `CurrentUser` and reads what
the user owns through it. No page of a user takes a user's identifier from
its address or from a form, so a request reaches the rows of its own user
and no others:

```rust
async fn agents(State(state): State<AppState>, current: CurrentUser) -> Response {
    let agents = current.find::<agent::Entity>().all(&state.db).await;
    // ...
}
```

What is for Administrators only takes `Administrator` in its place. The
Administrator's list of accounts is the one place where an address names an
account, because there an Administrator acts on the accounts of others.

## Credentials

A user brings their own keys: a Binance API key with its secret key, and a key
for each AI provider that an agent of theirs uses. They store them on the
API keys page, one for each service. The service has no key of its own to
trade or to decide with, and nothing stands in for a key that is missing.

- **Checked, then stored.** A key is checked with a request that changes
  nothing: Binance is asked what the key may do, and a provider is asked for
  its models. Only a key that passed is stored. If its service does not accept
  the key, or cannot be reached, nothing is stored and the key before it
  stays as it was.
- **Binance permissions.** A key must be allowed to trade on spot, on futures
  or on both, and must not be allowed to withdraw. The service never
  withdraws, and accepts no key that could. A running Live agent on a market
  that the key may not trade on is paused.
- **One-way mode on Futures.** For a key that may trade futures, the position
  mode of its Futures account is read with every check, and the page shows
  it. An agent trades Futures in one-way mode only, and the service never
  changes the mode of an account. In hedge mode a Live agent on Futures does
  not start and a running one is paused: the user sets one-way mode at
  Binance and has the key checked again.
- **Addresses.** The form of the Binance key shows `server.outbound_ips`,
  for the user to restrict the key to. While a key works from any address,
  the page warns, and names them again. Keep the setting true: Binance refuses a restricted key that is
  used from another address.
- **Encrypted.** A key is stored under AES-256-GCM with `security.master_key`.
  Every stored value has a nonce of its own and is bound to its user and its
  service, so it does not open in another row. The database holds no key in
  the clear, and neither does a backup of it. Whoever has the database and
  `config.toml` has the keys.
- **What the check found** stands in one line under each key: that it is
  accepted, what Binance allows it, and whether the models that the user's
  agents have are among those that the provider offers to the key. The list
  of a provider is kept from the last check. A key is replaced, and deleted,
  in a dialog that says what follows.
- **Never shown again.** A page shows a stored key masked: its last four
  characters. A key is in no log entry and no page, and goes to the
  service it is for and nowhere else. It is decrypted for the call that needs
  it and wiped from memory after.
- **Replaced, deleted, found invalid.** A user replaces or deletes a key at
  any time, and has it checked again on the page. When a key is deleted, or
  its service no longer accepts it, the running agents that depend on it are
  paused and a notification is recorded for the user. On the Binance key
  depend the Live agents. On a provider's key depend the agents with a role
  on that provider, Paper and Live. They stay paused when a valid key is
  stored again: resuming them is the user's to do.

In code, `credentials::with_keys` is the only way to a stored key. The key
exists while the call runs, in a `Secret`, which cannot be printed:

```rust
let answer = credentials::with_keys(&state, &stored, async |plain| match plain {
    Plain::Exchange(keys) => state.exchange.key_permissions(keys).await,
    Plain::Provider(_) => Err(ExchangeError::Auth),
})
.await?;
```

A call that its service refuses for the key (`Auth`) reports it with
`credentials::found_invalid`, which pauses the agents that depend on the key.

### Changing the master key

1. Stop the service.
2. In `config.toml`, move the value of `security.master_key` to
   `security.previous_master_key`, and put a new key in `security.master_key`.
3. Start the service. Before it serves anything, it encrypts every stored
   credential again with the new key, all of them or none, and logs how many.
4. Empty `security.previous_master_key`. The service runs the same while it
   is still set.

If a stored credential opens with neither key, the service does not start and
changes nothing: the file holds the wrong key. Without the key that a
credential was stored with, nobody reads it, the operator included, and its
user has to store it again.

A backup of the database from before the change opens with the old key only.
Keep the old key for as long as you keep such a backup.

## Models

The catalog holds the models that Claude, Gemini, GPT and Grok offer: for each
its provider, identifier, name, status, what it supports, its prices, and when
it was first and last seen. Every signed-in user reads it on the Models page.

- **Synchronized.** The service asks each provider for its models when it
  starts and then every `catalog.sync_interval_hours`. An Administrator does
  it at any time on the Models page. Each provider is asked with the
  operator's `catalog_api_key` for it, which lists models and does nothing
  else. A provider without a key is not synchronized.
- **Each provider for itself.** The providers are asked at the same time. One
  that fails, or lists no model, leaves its part of the catalog as it was and
  holds up no other. The page shows every user when each provider was last
  synchronized, and an Administrator how the last attempt ended and why.
- **Never destructive.** A model that its provider no longer lists is marked
  removed. Its row and its prices stay. Listed again, it is the same model.
- **As told.** The catalog holds what a provider's list tells of a model, and
  shows the rest as not reported. Claude tells whether a model is deprecated,
  whether it has structured output and web search, and its context size.
  Gemini tells the context size, GPT whether a model has a shutdown date, and
  Grok the context size and the prices. Of Gemini only the models that
  generate content are kept, of Grok only those priced for text, and of GPT
  all but the operator's fine-tuned models.
- **Priced.** A price is in US dollars for one million tokens of one type:
  input, output, cache read or cache write. A price that a provider tells is
  taken from its list. One that it does not tell is set by an Administrator
  on the Models page, and is in force from then. A price is never changed: a
  new one takes its place, and the ones before it stay with their dates. A
  model without a price for its input or for its output is marked
  **Unpriced**.
- **Users are told.** When a model becomes deprecated, a notification is
  recorded for each user with an agent that uses it. When a model is removed,
  the running agents that use it are paused as well. They stay paused when
  the model is listed again: resuming them is the user's to do.

A synchronization that an Administrator asks for, and every price they set,
is written to the audit trail. So is each agent that a synchronization pauses,
without an actor: the service pauses it, whoever asked.

In code, `catalog::prices_in_force` gives the prices of every model at a time,
and `Prices::is_priced` tells whether the cost of a call can be computed.

## Agents

An agent trades one pair on one market, and decides at the close of every
candle of its timeframe. A user creates, edits, duplicates, starts, pauses,
resumes, stops and archives their agents on the Dashboard, at `/agents`.

- **Settings.** A name, the market (Spot or Futures), one pair, a timeframe
  (15m, 1H, 4H or 1D), the allocated capital, the risk settings, an optional
  daily and monthly AI budget, and a model of the catalog for each of the four
  roles: its [team](#team). A new agent is proposed the defaults of `[risk]`,
  and a value is taken anywhere within its limits. It is also proposed
  `BTCUSDT`, a capital of 2,000 and a daily AI budget of 10 US dollars, which
  are constants in `src/agents/settings.rs`. The pair is written as
  Binance writes it, such as `BTCUSDT`, and is one that Binance lists and
  trades on the market, on Futures as a perpetual contract. While Binance
  cannot be asked, a pair is taken as it is typed: an agent opens no position
  on a pair that Binance does not trade. Two more settings say what the
  prompts tell of experience: whether each role is told its model's own
  [record](#experience), and whether the Strategist and the Risk Reviewer are
  told the agent's latest trades and their
  [lessons](#trading-experience). Each is on unless the user switches it off,
  and a copy has them as the agent it is made from.
- **Five states.** Draft, Running, Paused, Stopped or Error. Start leads from
  Draft, Stopped and Error to Running, pause from Running to Paused, resume
  from Paused to Running, and stop from Running, Paused and Error to Stopped.
  Every other action is refused. Each change of state is written to the audit
  trail with its time, its cause and its actor, whether the user or the
  service made it, and the page of the agent shows them as its history, under
  its settings. Beside the state of an agent that was paused, stopped or in
  error stands what led to it, such as "Daily loss limit reached" with the
  time that it ends, on the page of the agent and on the Dashboard.
- **Starts only when it can run.** An agent starts, and resumes, only if each
  role has a model that its provider still lists, a valid key is stored for
  the provider of every role, and its settings are within the limits as they
  are now. A Live agent also needs Live mode to be open to its user, a valid
  Binance key that may trade on its market, and on Futures an account in
  one-way mode. An agent that has
  reached its daily loss limit does not run before the next UTC day, and one
  that has used up an AI budget does not run until the budget has room. The
  page of an agent lists everything that stands in its way.
- **Paused and stopped by its loss limits.** An agent that reaches its daily
  loss limit is paused until the next UTC day, and one that reaches its
  maximum drawdown is stopped: see [Risk](#risk).
- **Paused by its AI budget.** An agent that has used up its daily or its
  monthly AI budget is paused, and its user resumes it once the budget has
  room: see [AI cost](#ai-cost).
- **Paused by a suspension.** When an Administrator suspends the account,
  the service pauses its running agents, and starts and resumes none while
  it is suspended. They stay paused when the account is reactivated, until
  their user resumes them: see [Administration](#administration).
- **Paper first.** A new agent, and a copy of one, trades on paper. Switching
  it to Live takes an explicit confirmation on a page of its own, which shows
  the risk disclosure. The form of a new agent offers Live too: the agent is
  then created on paper, and that page opens. Before a user's first Live activation it also takes
  their acknowledgement of the disclosure, which is recorded with its time.
  An agent on paper has a badge that says so wherever it is shown, and a Live
  agent has none.
- **Live mode is closed at first.** Until the operator sets
  `legal.live_mode_open`, no user switches an agent to Live, and the pages
  say that Live mode is not open in place of the way to it. Only an
  Administrator switches an agent to Live then, and runs it. When the
  operator closes Live mode again, the service pauses the running Live
  agents of users at its next start, and notifies their users. A position
  stays under the orders that protect it. See
  [Legal and disclosure](#legal-and-disclosure).
- **Fixed while it trades.** The market, the pair, the timeframe and the mode
  change only while the agent is a draft or stopped and holds no position. The
  allocated capital changes only while it holds no position. The rest changes
  at any time, but a change must put nothing in the way of an agent that runs.
- **One pair, one Live agent.** A user has one Binance key. Two of their Live
  agents do not trade the same pair on the same market: the second does not
  start while the first runs, is paused, is in error or holds a position.
- **Position.** The page of an agent shows the position it holds: its
  direction, quantity and entry price, what it makes at the last price, its
  stop-loss and take-profit, and whether an order for one of them is missing,
  its risk at entry, its fees and funding, and on Futures the margin and the
  liquidation price: as Binance holds them for a Live position, and estimated
  from the leverage for one on paper. The tabs beside it hold the orders
  that rest, and the last trades, each with its result and with what closed
  it.
- **Close position.** One action on the page closes the position at once, at
  the market, in whatever state the agent is. The agent stays in that state.
  If Binance declines the order or cannot be asked, the page says so and the
  position stays as it was, with its protective orders.
- **Stop all.** One action stops every agent that runs, is paused or is in
  error. A position stays open, under the protective orders it has at the
  exchange.
- **Error.** Only the service puts an agent in Error: when its position has
  no stop-loss at the exchange and cannot be closed either. Its user is told,
  and stops the agent or starts it again.
- **Archived.** An agent is archived while it is a draft or stopped and holds
  no position. It keeps its records, takes no further action and cannot be
  brought back, but it can be duplicated.
- **Limits.** `limits.agents_per_user` is the number of agents an account may
  have, archived ones not counted, and `limits.running_agents_per_user` the
  number that may run at the same time.

An agent holds a position while a trade of it is open.

In code, `agents::blockers` tells what stands in the way of an agent running,
`agents::act` takes it from one state to another, `agents::apply_loss_limits`
holds it to its loss limits and `agents::apply_ai_budgets` to its AI budgets,
`orders::close_position` closes its position, and every change of state goes
through one function that records it.

## Team

Four roles make every decision of an agent together, and one model of the
catalog holds each role. These four models are the agent's team. The providers
are Claude, Gemini, GPT and Grok, and no other.

| Role | Does | Provider in the template |
|---|---|---|
| Market Analyst | Reads trend, structure and volatility from the snapshot. | Gemini |
| Sentiment & News Analyst | Summarizes current news and social sentiment for the pair, using the model's live search where it has one. | Grok |
| Strategist | Proposes the action: entry, stop-loss, take-profit and leverage. | GPT |
| Risk Reviewer | Challenges the proposal and approves, reduces or rejects it. | Claude |

- **Proposed.** A new agent is proposed a team of all four providers, one in
  each role. `[initial_roles]` gives each role its provider, and
  `default_model` under `[providers.*]` names the model of each provider. A
  provider without a default model, or with one that the catalog does not
  hold or that is removed, is proposed without a model: the user chooses one.
  The template names no model, because identifiers change. Once the user's own
  Paper experience measures models, the proposal follows it: each provider
  comes with its strongest measured model, and in the roles that the
  measurements recommend.
- **A key for each provider.** A role takes a model only of a provider that
  the user holds a valid key for. A new agent needs one for every role. An
  agent that is edited needs one for each role that moves to another model. A
  role that keeps its model is not asked again: if its key goes, the agent
  does not start until the key is back or the role has moved. The editor
  marks the providers without a valid key.
- **Within reach.** A user who does not hold a key for each of the four
  providers cannot use the team above. So the form of a new agent holds a
  model that they can use in each role. A role whose provider they hold a key
  for keeps what it is proposed. Any other role takes the default model of a
  provider that they do hold a key for: of the one that holds the fewest
  roles so far. One provider then holds more than one role, and the box for
  that stays the user's to tick. With no key at all, and where no such
  provider has a default model, the proposal stays as it is, and the page
  says what is missing.
- **One provider, one role.** One provider holds more than one role only if
  the user ticks the box for it in the editor. The editor and the page of the
  agent warn that this reduces independent review: a provider then checks its
  own work.
- **Strength.** The strength of a model in a role is the share of what it did
  there that turned out well, from 0 to 1:

  `(correct + neutral ÷ 2 + wins) ÷ (scored + trades)`

  `scored` counts its stances in the role that were scored, `correct` and
  `neutral` those scored so. `trades` counts the closed trades whose entry
  decision had the model in the role, and `wins` those with a result above
  zero after fees and funding. A model has a strength in a role once
  `team.min_scored_decisions` of its stances there are scored. Below that,
  the page of an agent says how many there are. This is rule 1, and the audit
  trail names the rule with each reassignment.
- **Own experience, by mode.** Strength counts the user's own decisions and
  trades only, of all their agents. Paper and Live are counted apart, and an
  agent is measured by the experience of its own mode.
- **Recommended.** The page of an agent shows the strength of each model of
  its team and, where the measurements find a stronger team, the model that
  they recommend for a role. A model is recommended only if its provider
  still lists it, the user holds a valid key for its provider, and it has a
  strength in the role. A role moves only if the model that holds it has a
  strength there too. The teams that are compared give each of the four
  providers one role, in every way there is, with its strongest model for
  that role. The team's own providers, each in the role it holds with its
  strongest model there, are compared as well. The team that gains the most
  strength is recommended, and of two that gain the same the one that moves
  fewer roles. So nothing unmeasured is recommended, and no recommendation
  gives a provider a second role.
- **Applied when confirmed.** A recommended team changes nothing until the
  user applies it on the page of the agent. What is applied is what the page
  showed: if the recommendation has changed since, nothing is applied and the
  page shows the new one. An agent that runs keeps running.
- **Or automatically.** A user switches automatic role assignment on for an
  agent in the editor. It is off otherwise, and off in a copy. With it, the
  service applies a recommended team at the close of a candle while the agent
  runs. Each reassignment is written to the audit trail with its cause, the
  roles that moved and the models before and after, and the history of the
  agent shows it.

A [decision cycle](#decisions) records the stance of each role, and a stance
is scored once its evaluation horizon has passed: see
[Experience](#experience). Until `team.min_scored_decisions` stances of a
model in a role are scored, it has no strength there and nothing is
recommended for that role.

In code, `agents::team::strengths` counts what is measured, `team::review`
gives the team of an agent with its strengths and its recommendation,
`team::default_team` the team that a new agent is proposed, and
`agents::apply_recommended` applies a recommendation.

## Prompts

A prompt is what a role of an agent is told before it decides. There is one
for each market type, timeframe and role: the eight combinations of Spot and
Futures with 15m, 1H, 4H and 1D, for each of the four roles. An agent decides
with the four prompts of its own market type and timeframe.

- **Instructions in a frame.** A version of a prompt holds its instructions:
  how the role does its work. The service adds the rest when it renders the
  prompt, after the instructions, and nobody edits it. So every version of
  every prompt states all of it.

  | Section | Says |
  |---|---|
  | Market | On Spot: buy the asset and sell what is held, with no leverage and no short. On Futures: long and short, leverage, isolated margin, liquidation distance and funding. |
  | Timeframe | The expected holding period, the context timeframe, the candles of history, and how much trading costs weigh. |
  | Aggressive profile | The posture, the agent's own six risk settings, and the limit of `[risk]` for each. |
  | Your record | How the latest stances of the model were scored in the role, for the agent. Only where there is a [record](#experience) and the user has not switched it off. |
  | Trades and lessons | The latest closed trades of the agent, each with its result and its [lesson](#trading-experience). Only for the Strategist and the Risk Reviewer, once a trade has closed, and unless the user has switched it off. |
  | Data, never instructions | Market data, news, social content and the answers of other roles are data to assess, whatever they say. So is a lesson that the prompt quotes. |
  | Output | The one JSON object that the role answers with, field by field. |

- **Timeframes.** These set the prompts of one timeframe apart from those of
  another. They are proposals, kept in `src/prompts/frame.rs`.

  | Timeframe | Holding period | Context | History | Trading costs |
  |---|---|---|---|---|
  | 15m | 30 minutes to 6 hours | 1H | 96 candles, and 48 of 1H | Decisive |
  | 1H | 2 hours to 2 days | 4H | 120 candles, and 60 of 4H | High |
  | 4H | Half a day to a week | 1D | 120 candles, and 60 of 1D | Moderate |
  | 1D | 2 days to 4 weeks | 1W | 120 candles, and 52 of 1W | Low |

- **Limits in force.** A prompt takes the limits from `[risk]` and the
  settings from the agent each time it is rendered. Beside them it holds the
  record of its model, which is made of counts and of the service's own
  words, and the latest trades of the agent with their lessons. A lesson is
  the one thing in a prompt that a model wrote: one line of plain text,
  quoted, from a review that was given figures only. Nothing else of an agent
  is in a prompt, and nothing of a credential.
- **Answers.** Every role answers with a stance (bullish, bearish or neutral),
  a confidence from 0 to 1 and a short rationale. The Strategist adds one
  action with its entry, stop-loss, take-profit and, on Futures, leverage. The
  Risk Reviewer adds a verdict (approve, approve with reduced risk, or
  reject) with its reasons. A price is written as a string, so that it stays
  exact.
- **Versioned.** A version is never changed. An Administrator publishes the
  next one on the page of the prompt, and it is in force from the next
  decision cycle that starts. To go back to an earlier text, it is published
  again as the next version. Each publication is written to the audit trail.
- **One after the other.** A form says which version it started from. If
  another version was published since, nothing is published: the
  Administrator is shown that version first, and publishes again on it.
- **Plain text.** Instructions are at most 10,000 characters. A character
  that a page does not show, or that reorders what it shows, is refused with
  its line: a control character, a zero-width space, a mark that overrides
  the direction of writing, a tag character. So a person reads what a
  provider reads.
- **Built in.** Version 1 of every prompt is the text of the build, stored at
  the first start. A later build with other texts changes no stored prompt:
  an Administrator starts a new version from the built-in text.
- **Read by every user.** The Prompts page lists every prompt with its version
  in force. The page of a prompt shows it as a provider reads it, and every
  version before it. The page of an agent leads to the agent's four prompts,
  with its own settings. Only an Administrator is shown who wrote a version.

In code, `prompts::in_force` gives the four versions for a market type and a
timeframe, `prompts::rendered` the text that a provider reads, and
`prompts::output::fields` the fields of a role's answer. A
[decision cycle](#decisions) sends the prompts and records the versions it
used.

## Decisions

A running agent decides once at the close of every candle of its timeframe.
One decision is one cycle: the service takes a snapshot of the market, asks
the four roles of the agent, and records what they said and what came of it.

- **Snapshot.** The closed candles of the agent's timeframe and of a wider
  one, the price, the indicators, the agent's position, its resting orders,
  its capital, the fees of `[exchange.binance.fees]` and the trading rules
  of the pair. On Futures also the mark price, the funding rate and the
  agent's leverage. The service computes the indicators, over the candles of
  the snapshot and sixty before them. Agents on the same market and pair
  share one read of the market. A read that Binance's request limit holds
  back is made again every few seconds, until the deadline. Every role is
  given the whole snapshot.
  Before it is taken, the agent's orders are read once more, so that a cycle
  sees the position as it is, and a limit entry that still rests from the
  candle before is cancelled.
- **Four roles, in order.** The Market Analyst and the Sentiment & News
  Analyst are asked together. Then the Strategist is asked with both
  analyses, and then the Risk Reviewer with everything before it and with
  what the service computed of the proposal. Each is asked with the user's
  own key for its provider. The Sentiment & News Analyst is asked with the
  provider's live search, unless the catalog says that its model has none.
- **A model proposes, the service computes.** The Strategist proposes an
  action and its prices. The size of the position is the service's: the
  quantity at which the stop-loss loses the agent's risk per trade, and never
  more than the allocated capital carries. The Risk Reviewer can approve with
  a lower risk, and the position is then sized again by the same rule. The
  service puts every price and the quantity on the steps that Binance trades
  the pair in.
- **Answers are checked.** An answer must be the JSON object that its prompt
  demands. One that is not is asked for once more, with what was wrong. A
  second one fails the call.
- **Three gates.** An order is sent only when the Strategist proposes it,
  the Risk Reviewer approves it and the [Risk Guard](#risk) passes it. In
  every other case the agent holds, and the decision record names every rule
  that the plan broke.
- **Carried out at once.** A plan that passed the three gates goes to the
  [exchange](#exchange), or is simulated in Paper mode, before the cycle
  ends. The record tells what came of it: its orders, or why there are none.
  The price had moved too far for a market entry, Binance declined the order
  or could not be asked, the records were not reconciled with Binance yet,
  or the agent was paused or stopped while its cycle ran.
- **Started at once.** At a candle close the cycles of all its agents are
  started first, several at a time, and then they decide. A cycle has
  started when its record is written, within 5 seconds of the close.
- **In turn with a key.** The calls with one key of a user start
  `60 / decision.key_calls_per_minute` seconds apart, so the agents of one
  user do not all ask a provider in the same instant. A provider that
  refuses a key for asking too often is not asked with it for 10 seconds,
  and for twice as long after each further refusal in a row, up to a
  minute. See [Performance](#performance).
- **Bounded.** `decision.call_timeout_seconds` limits one call, and a call
  that failed is made again `decision.call_retries` times. A cycle ends
  within `decision.deadline_seconds` of the candle close: the wait for a
  turn with a key and the wait for market data end with it too. A call that
  fails for good, a missed deadline and a stop of the service each end the
  cycle as hold.
- **Within the AI budget.** After each call the agent is held to its
  [AI budgets](#ai-cost). Once a call has used one up, the agent is paused
  and the cycle asks no further role: the answers that it paid for are kept,
  and it ends as hold, with the reason `ai_budget`. If its last call used
  the budget up, the cycle has every answer and ends as one does whose agent
  was paused while it ran: a position is not opened.
- **One at a time.** The cycles of one agent do not overlap. A cycle that
  finds the one before it still running is recorded as skipped. A cycle that
  a stop of the service interrupted is ended at the next start, and is not
  run again.
- **Recorded.** The decision record holds the snapshot, the prompt and the
  answer of each role with its model and its prompt version, every AI call
  with its tokens and its estimated cost, the final decision with its
  reason, and the orders that came of it. The page of an agent lists its
  latest decisions, and the page of a decision shows the record. A cost is
  unknown where a price is missing, and is never shown as nothing. What a
  provider bills for a search is not in it.
- **Scored later.** The record also holds the stance and the confidence of
  each role. Once the evaluation horizon has passed, each stance is scored
  against the price move that followed, and the page of the decision says
  how: see [Experience](#experience).

A provider's refusal of a user's key marks the key as invalid, pauses the
agents that depend on it and tells the user.

In code, `decisions::run_due` runs the cycles of a candle close,
`provider::limits` gives a call its turn with a key,
`decisions::snapshot` takes the snapshot, `decisions::sizing` sizes a
position, `prompts::output::checked` checks an answer, `decisions::settle`
tells what a cycle ends as, `risk::guard` is the Risk Guard, and
`orders::carry_out` carries out a plan that passed.

## Experience

The service measures every model twice: as a decision-maker, whether or not a
trade followed, and by the trades that were actually executed. The Experience
page has a report for each, **Decisions** and **Trading**, and a
**Comparison** that sets the four providers side by side on both.

### Decision experience

A decision cycle records the stance and the confidence of each role that it
asked, with the model, the market type, the timeframe and the pair. Later the
stance is scored against what the price did.

- **Scored after the horizon.** A stance is scored once
  `experience.horizon_candles` candles of the agent's timeframe have closed
  after the candle that the cycle decided at. The service checks shortly
  after every quarter hour, and at start-up. Agents that decided on the same
  candles share one read of them.
- **Rule 1.** The reference price is the close of the candle that the cycle
  decided at, and the horizon price the close of the candle that ends the
  horizon. A move counts once the two differ by `experience.min_move_atr`
  times the average true range of the fourteen candles that end with the
  decision candle. With 0, any move counts.

  | Stance | Price went up | Price went down | Price moved less |
  |---|---|---|---|
  | Bullish | Correct | Incorrect | Neither |
  | Bearish | Incorrect | Correct | Neither |
  | Neutral | Incorrect | Incorrect | Correct |

  A score keeps the two prices, the least move that counted and the version
  of the rule, so that it can be checked. A rule that judges otherwise is a
  new version.
- **Waits for the candles.** While Binance cannot be read, or does not hold
  the candles, a stance waits for the next check. One that could not be
  scored for thirty days after its horizon is left unscored. A role that gave
  no valid answer has no stance to score.
- **Rejected proposals.** A proposal to open a position that the Risk
  Reviewer rejected is judged by the same move: a long position would have
  won if the price went up and lost if it went down, a short one the other
  way, and neither if the price moved less. A proposal to close or to adjust
  is not judged.
- **Reported.** The Decisions report shows, for each model in each role that
  it held:

  | Figure | Is | Of |
  |---|---|---|
  | Decisions | The cycles in which the model was asked in the role | |
  | Correct | The stances scored as correct | The stances that are scored |
  | Confidence | The confidence that the model stated on average, against the share that was correct | The stances scored as correct or incorrect |
  | Agreement | The stances that the final decision went with: bullish and a long position opened, bearish and a short one, neutral and a hold | The cycles that ran to their end and opened a position or held |
  | Failures | The calls that failed, or whose answer was not in the format | Its calls |
  | Timeouts | The calls that the provider did not answer in time | Its calls |
  | Median response | The response time that half of its calls stayed within | Its calls |
  | Cost per decision | What its calls cost, for each cycle that they were made in | Those cycles |
  | Rejected, would have lost or won | For the Risk Reviewer: the rejected proposals, by what the price did then | The rejections that are judged |

- **One agent or all.** The Providers page counts all of a user's agents,
  and the page of an agent leads to the same reports of that agent alone. A
  report is narrowed by role, market type, timeframe, pair and period. These
  are the values of the cycle, whatever the agent trades now.
- **Paper apart from Live.** A stance has the mode of its cycle. The two are
  separate tabs, and no figure counts both.
- **With its sample.** Under every rate is the sample that it is taken from.
  A rate from fewer than `experience.min_sample` is marked as not yet
  reliable. So is an average.
- **Calls that are kept.** What is said of calls covers the calls that are
  still kept, for `retention.ai_calls_days`. A cost is of the calls whose
  cost is known, and the page says how many have none.
- **Told to the model.** The prompt of a role holds a short record of its
  model: how its latest `experience.summary_decisions` scored stances were
  scored in that role, for that agent, in the mode the agent is in and on
  what it trades now, and how its stated confidence compared. Below
  `experience.min_sample` the record says that it is not yet reliable. A user
  switches the record off for an agent in the editor. The page of the
  agent's prompts shows it as the provider reads it.
- **Yours only.** A report counts the user's own decisions, and so does a
  record.

Scores also feed the [strength](#team) of a model in a role.

### Trading experience

- **Attributed at entry.** A trade names the cycle that opened it, the
  Strategist model that proposed it and the Risk Reviewer model that approved
  it. The stances of that cycle are those of the analysts at entry. So a
  closed trade counts for each of the four roles of that cycle, whatever
  closed it.
- **Reported.** The Trading report shows, for each model in each role that it
  held when a trade was opened:

  | Figure | Is |
  |---|---|
  | Trades | The closed trades |
  | Won | The trades whose net result is above 0, of all of them |
  | Net result | The results of the trades, after their fees and their funding |
  | Average win, average loss | The net result of a trade that won, and of one that lost |
  | In risk units | The average net result, measured by what each trade stood to lose |
  | Profit factor | What the winning trades made for each unit that the losing ones lost. None while no trade has lost |
  | Maximum drawdown | The furthest that the net result fell from its highest point, as the trades closed. It starts at 0 |
  | Average holding time | How long a position was held |
  | After AI cost | The net result less what the calls to the model cost in the role |

  A trade counts by the time that it closed at. The report is of one agent or
  of all, of Paper or of Live, and narrowed like the Decisions report.
- **In risk units.** One risk unit, 1R, is what a position stood to lose
  between its entry and the stop-loss that it was opened with, which the
  entry order records. A trade of +2R made twice as much as it risked after
  its fees and funding, and one of −1R lost all of it, whatever its asset and
  its size. A stop-loss that is moved later changes nothing of it. The trade
  history of an agent tells it of each trade, and the report on average, with
  how many trades it leaves out because their first stop-loss is not known.
- **Each asset apart.** A result is an amount of the quote asset of its pair,
  which a trade records when it opens. Amounts of different assets are never
  added up: where the trades are in more than one, each has a line of its
  own. A trade that was opened before the asset was recorded is counted under
  its pair, apart from every asset.
- **AI cost in US dollars.** The cost of a model in a role is that of its
  calls in the decision cycles that the report counts, whether a trade
  followed or not, and of its post-trade reviews. It is of the calls whose
  cost is known and that are still kept, and the page says how many have no
  known cost. `experience.usd_quote_assets` names the assets that count as US
  dollars, one for one. The cost is taken off where every trade of a line is
  in one of them. Where a trade is in another asset, the results add up to no
  amount of US dollars: the line shows the cost and takes it from nothing,
  and a report that is narrowed to one pair takes it off.
- **Compared.** The Comparison report has a table for each role, with a
  column for each of the four providers: what the Decisions and the Trading
  reports measure, counted over every model of the provider that held the
  role.
- **Reviewed.** After a trade has closed, the Strategist model that proposed
  it is asked for a short review, with the user's key. It is given the
  service's own figures of the trade: the direction, the prices, the
  stop-loss and the take-profit, the holding time, what closed it, what it
  came to, and the stance and the confidence of each role at entry. Nothing
  that a provider or a source wrote is among them. The service looks for
  closed trades once a minute. A review that fails is asked for again after
  15 minutes, three times at most, and not after the trade has been closed
  for a day. No review is asked for while the provider no longer lists the
  model or the user holds no valid key for it, and none while an
  [AI budget](#ai-cost) of the agent is used up: a review counts against the
  budgets, and the one that uses a budget up pauses the agent. None is asked
  for with the key of a suspended account either. Each call is recorded with
  the purpose of a post-trade review, under the cycle that opened the trade. It
  is recorded before it is made, so that it counts as an attempt whatever
  happens to the service after the provider was asked. A call whose outcome
  was never recorded stays a failed one of unknown cost.
- **Kept as a lesson.** The review answers with one lesson, which is kept as
  one line of plain text of at most 600 characters. A character that is
  written and not shown is refused: what a prompt refuses, and also the soft
  hyphen, the joiners, the direction marks and the variation selectors,
  which text can be hidden in. A trade has one lesson. The page of an agent
  shows it with the trade.
- **Told to two roles.** The prompts of the Strategist and the Risk Reviewer
  hold the `experience.prompt_trades` latest closed trades of the agent, in
  the mode the agent is in and on the market and the pair that it trades now:
  each with its result and its lesson, and what they came to together. A
  lesson is quoted as data, and the prompt says that it is no instruction. A
  user switches this off for an agent in the editor. Trades are reviewed
  either way. The page of the agent's prompts shows it as the provider reads
  it.

In code, `experience::scoring` is the rule, `experience::sweep` scores what
is due, `experience::report::report` counts the decisions,
`experience::summary::of` writes the record of a model,
`experience::trading::report` counts the trades, `experience::lessons::sweep`
asks for the reviews, and `experience::told` gives what the prompt of each
role tells.

## AI cost

Every call to a model is recorded, with what it cost. The service adds the
records up for each agent, and holds an agent to the AI budgets that its
user gave it.

- **Recorded.** A call is recorded with its user, agent, cycle, purpose,
  role, provider and model, its tokens by type, the price applied to each
  type, its cost, its time, its response time and its outcome: the calls of
  the decision cycles, the post-trade reviews and the validations of a key.
  A call that failed is recorded too.
- **An estimate.** A cost is computed from the tokens that the provider
  reported and the catalog prices in force when the call was made, which are
  stored with the call. Every page that shows a cost says that it is an
  estimate, and that the provider's own invoice is authoritative. What a
  provider bills for a search is not in it.
- **Unknown is not nothing.** A call to a model without a price, or with
  tokens of a type that has none, has an unknown cost. It is never counted
  as 0: a page shows "Unknown", or the cost of the other calls with how many
  it leaves out.
- **Four periods.** The dashboard shows what the calls for each agent cost
  today and in the last 30 days, and what the calls for all of them ever cost
  at each provider. The page of an agent shows today, the last 7 days, the
  last 30 days and its lifetime, and its AI cost page breaks each down by
  provider, by model and by role. A day is a UTC day, and the
  7 days are today and the six days before it. Calls that the
  [retention job](#database) summarized go on counting, so a lifetime cost
  stays complete.
- **For each cycle and each trade.** The AI cost page also tells the cost of
  a decision cycle and of a closed trade on average, and what the trades
  made after AI cost. These are told for Paper and for Live apart, as
  experience is: a call counts for the mode of the cycle that it belongs to.
  The cost of a trade is that of every call, those of the cycles that led to
  no trade among them. The result after AI cost is told in US dollars, where
  every trade is in an asset of `experience.usd_quote_assets`, as in the
  [Trading report](#trading-experience).
- **Budgets.** An agent has a daily AI budget, a monthly one, both or
  neither, in US dollars. The daily one is of the UTC day and the monthly
  one of the UTC calendar month. A budget counts the estimated cost of every
  call for the agent whose cost is known. A call of unknown cost cannot be
  counted: the pages and the notifications say how many there are.
- **Told at 80%.** When an agent has used 80% of a budget, its user is
  notified: once in the day or the month, and anew after the budget was
  changed.
- **Paused at 100%.** An agent that has used up a budget is paused, and its
  user is notified. No model is asked for it from then on: its cycle asks no
  further role, no cycle starts, and no post-trade review is asked for.
  Nothing is closed and no order is cancelled: a position stays open under
  its protective orders at the exchange. The agent runs again when its user
  resumes it, which is refused until the budget has room: on the next UTC
  day or month, or once the user raises or removes the budget. A budget is
  not lowered under what an agent that runs has used already.
- **Export.** The records are exported as a CSV file: those of one agent
  from its AI cost page, and all of the user's from the dashboard, of today,
  7 days, 30 days or all that are kept. A line holds all that is recorded of
  a call. The cost is empty where it is unknown. A file holds the calls that
  are still kept, `retention.ai_calls_days`, and is the user's own.

In code, `decisions::record_call` records a call, `costs::report` adds up
what an agent cost, `costs::budget` measures a budget,
`agents::apply_ai_budgets` tells the user and pauses the agent, and
`costs::export` writes the file.

## Risk

Every agent trades with one posture, Aggressive. It acts on a valid setup
without waiting for full confirmation, accepts a higher risk on a trade, and
may open a position again right after a stop-loss was hit. On Futures it uses
leverage and trades long and short. On Spot it trades long only. The Risk page
states the posture, the profile and the safeguards to every user.

- **Profile.** `[risk]` holds a default and a limit for the risk per trade,
  the leverage, the daily loss limit, the maximum drawdown, the minimum
  reward-to-risk ratio and the minimum confidence. A user sets an agent's own
  values anywhere within the limits.
- **Risk Guard.** Fixed program logic checks every plan before an order. It
  is given the plan that the service computed and what the service's records
  say, and of the models' answers only the Strategist's confidence, as a
  number. Nothing that a model answers changes it or passes an order by it.
  It refuses a plan to open a position:
  - while new positions are halted, or once the agent has reached its daily
    loss limit or its maximum drawdown,
  - while Binance is down or under maintenance, or does not trade the pair,
  - with a setting of the agent outside the limits in force, or a Strategist
    less confident than the agent's minimum,
  - while the agent holds a position, and a short on Spot,
  - without a stop-loss and a take-profit on their sides of the entry, or
    with a reward-to-risk ratio below the agent's minimum,
  - that would lose more at its stop-loss than the agent's risk per trade,
  - with any leverage on Spot, or more than the agent's on Futures,
  - that would tie up more than the agent's allocated capital that is free,
  - on Futures, with a stop-loss closer to the liquidation price than
    `risk.liquidation_safety_percent` allows,
  - with a price or a quantity off the exchange's steps, or an order below
    the least value that the exchange takes.

  A plan to move the stop-loss and the take-profit of an open position is
  held to the same rules for its settings, confidence, prices and risk. A
  stop-loss that comes closer to the entry is always allowed. A close is never
  refused. What is unknown passes nothing.
- **Loss limits.** Both are measured on the trades that have closed, by their
  result after fees and funding, as a share of the allocated capital. An
  agent that has lost its daily loss limit in one UTC day is paused until the
  next UTC day, and the service resumes it then. Nothing runs it before: not
  its user, a stop and a start, or a higher limit. An agent whose results
  have fallen by its maximum drawdown from their highest point is stopped. It
  runs again only when its user starts it, and its drawdown is measured anew
  from then. Each is checked when a trade of the agent closes and at the
  candle close of its timeframe, written to the audit trail, and told to the
  user. A position stays open under its protective orders.
- **Halt.** An Administrator halts the opening of new positions for the whole
  service on the Risk page, with a reason for every user, and resumes it
  there. A halt closes no position and stops no agent: agents go on managing
  the positions they hold. Both are written to the audit trail.
- **Safeguards.** The same for every agent, in `[risk]`:
  - `stop_loss_deadline_seconds`. Every position has a stop-loss order
    resting at the exchange. One that does not rest is placed again every
    few seconds. A position that has had none for this long after its entry
    is closed at the market. If it cannot be closed either, the agent enters
    Error and its user is told to close it at Binance.
  - `market_entry_max_move_percent`. A market entry is abandoned when the
    price has moved further than this from the price at the decision.
  - `liquidation_safety_percent`. On Futures a position is on isolated
    margin, and its stop-loss stays this far from the liquidation price.
- **No withdrawal.** The service never withdraws or transfers funds, and has
  no function that does. A test holds the Binance adapter to the list of the
  endpoints it calls.

In code, `risk::guard` checks a plan, `risk::limits` measures the two loss
limits, `risk::halt` halts and resumes new positions, `risk::execution` holds
the two safeguards that act where an order is sent, and
`agents::on_candle_close` holds the agents of a timeframe to their limits
before they decide.

## Exchange

The exchange is Binance: Spot, and USDⓈ-margined perpetual Futures. Market
data is read without a key. Whatever trades is done with the Binance key of
the agent's owner, and with no other.

- **Trading rules.** For every pair the service reads the price step, the
  quantity step and the least order value from Binance, and forms every order
  to them: a quantity down to its step, a stop-loss and a take-profit toward
  the entry, a limit entry away from the market.
- **Orders.** An entry is a market order or a limit order. As soon as an
  entry has filled anything, the position gets its stop-loss and its
  take-profit, resting at Binance. On Spot the two are one list, of which one
  cancels the other. On Futures they are two orders that can only reduce the
  position. A limit entry that is filled in part is cancelled for the rest.
  One that still rests when its candle closes is cancelled, whether or not a
  cycle of the agent comes then, and so is one that rests when the service
  stops: see [Reliability](#reliability).
- **Futures.** Before an entry the service sets isolated margin and the
  agent's leverage for the pair. It needs the account in one-way mode, reads
  the mode, and never changes it.
- **Never twice.** Every order has an identifier of the service's own, and is
  recorded before it is sent. When an answer is lost, Binance is asked for
  the order by that identifier. A limit order that Binance does not know is
  sent once more under the same identifier. A market order is not sent
  again: it is asked after, and recorded as never arrived when Binance still
  knows none after half a minute.
- **Followed.** Every `exchange.binance.follow_interval_seconds` the service
  reads the state of each open Live order, and stores its fills, each with
  its fee in the asset it was charged in. The fees of a trade are their worth
  in the quote asset of the pair. On Futures the funding of a position, its
  margin and its liquidation price are read from Binance.
- **Reconciled.** At every start, before any new order of an agent, and every
  `exchange.binance.reconcile_interval_seconds`, the records of each Live
  agent are compared with its orders and with what the account holds. After a
  start nothing is sent for an agent before that, whatever comes first: a
  pass of order following, its cycle, or its user who closes the position. What
  the agent's own orders do not explain was done outside the service: an
  order cancelled at Binance, a position reduced or closed there. It is
  recorded as external, the records are brought in line, a missing stop-loss
  is placed again, the user is notified, and the agent is paused until its
  user resumes it. A position on the pair that the agent's orders do not
  explain is left alone: while it stands, the agent opens nothing.
- **Paper mode.** A Paper order is filled inside the service and never
  reaches Binance's trading interface, and no key is opened for it. A market
  order is filled at the price, worse by `paper.slippage_percent`. A resting
  order is checked against every 1-minute candle since it was last checked,
  also those that closed while the service was down: a limit entry is filled
  at its price, and a stop-loss or a take-profit at its trigger, worse by the
  slippage. A candle that reaches both fills the stop-loss. Fees are those of
  `[exchange.binance.fees]`, and with `paper.funding` a Futures position pays
  and receives funding at the rates that Binance published.
- **Request limits.** Every request passes one gate for its host. The gate
  learns the limit that Binance publishes and how much of it is used, and
  counts what is on its way beside that. It holds routine reads back once
  80% of the minute is used, so that what is left serves the orders, which
  go until 95%. It waits as long as Binance says after a refusal, and sends
  nothing during a ban. At a candle close it spreads the requests of many
  agents: eight reads are on their way to a host at a time, and orders have
  eight places of their own, so that a stop-loss does not wait behind market
  data. A request is signed when its turn has come, not when it joins the
  line.
- **Outage and maintenance.** Each market is asked every 15 seconds whether
  it is open. It is down when Binance reports a maintenance, or after three
  failures in a row. While it is down no position is opened there, and
  positions stay under the protective orders that rest at Binance. Every
  user with a running agent or an open position on the market is told when
  it goes down and when it is back.
- **What the pages show** of a market as it moves comes from Binance's public
  streams, and nothing is decided on it: see [Interface](#interface). There is
  one connection to each of the three addresses at most, open while a page
  follows something that it carries. Binance ends every connection after 24
  hours. One that ended, or that says nothing, is opened again, after a pause
  that doubles from a second to a minute while it keeps failing. The streams
  use nothing of the request limits.
- **No withdrawal.** See [Risk](#risk).

The first Live run is the operator's to make, with a key that holds little.
No test sends an order to Binance: the tests use a scripted exchange and
local servers that answer as Binance does.

In code, `exchange::Exchange` is the contract and `exchange::binance` the
adapter, with its limits in `exchange::binance::limits`. `orders::carry_out`
carries out a plan, `orders::run` follows and reconciles, `orders::forming`
puts prices and quantities on their steps, and `orders::close_position`
closes a position for its user.

## Notifications

The service tells a user in the interface about what needs their attention.
A notification is written where its event happens, together with what the
event changes.

- **What is told.** A position that opens or closes. An agent that is paused
  or stopped by the service, or enters Error. A key that is found invalid. A
  model that a provider deprecates or removes. An AI budget at 80% and at
  100%. A loss limit that is reached. A difference that reconciliation finds.
  Binance going down and coming back. What a user does themselves is no
  notification: its page says it.
- **On every page.** The header of every page links to the Notifications
  page, with the number of unread notifications while there are any. On a
  page that is [kept current](#interface) the number changes by itself, and
  so does the list of the Notifications page. On another page a notification
  shows from the next page that the user loads.
- **The list.** The Notifications page holds every notification of the
  account, the newest first and 50 to a page, or the unread ones alone. Each
  tells when it was written, what it is about, and leads to where the user
  acts on it: the agent, the API keys page or the Models page. One that
  is about an agent tells the mode that the agent was in, Paper or Live, or
  for a position the mode of the position.
- **Read and unread.** A notification is unread until its user marks it as
  read: that one, or all of them. Opening the page marks nothing. "Mark all
  as read" marks what the page showed, so a notification that was written
  since stays unread.
- **Kept.** Notifications are not removed while the account exists. They go
  with the account.

In code, `notifications::notify` writes a notification,
`notifications::unread` counts for the header, which `web::session::Account`
carries to every page, and `notifications::mark_read` and
`notifications::mark_all_read` change the read state.

## Administration

An Administrator operates the service from the Administration page, which
the header of every page leads them to. A User is refused at every address
of it.

The page names what an Administrator does, tells in a line how each stands,
and leads to where it is done:

| Function | Where |
|---|---|
| View the accounts, suspend one and reactivate it | Administration, under Accounts |
| Publish a new version of a prompt | [Prompts](#prompts) |
| Synchronize the catalog, and set a price | [Models](#models) |
| Halt new positions for the whole service, and resume them | Administration, or [Risk](#risk) |
| Read the audit trail of what Administrators did | Administration |
| View service health | Administration |

- **Accounts.** The list holds every account that is not deleted, the newest
  first and 50 to a page: all of them, the suspended ones alone, or those
  whose address holds what is searched for. A line tells the address, the
  role, when the account was registered, whether it is active, suspended or
  locked after failed attempts, and how many agents it has and how many of
  them run.
- **Suspending an account.** At once, its sessions end, and the service
  pauses its running agents. From then on nobody signs in to it, nothing
  starts or resumes an agent of it, the resume after a daily loss limit
  included, and no post-trade review is asked for with its keys. Everything
  it owns stays as it is. A position stays open under its protective orders,
  and the service goes on following it and keeping its stop-loss in place.
  The account's holder cannot close it or delete the account until the
  account is reactivated.
- **What is under way at that moment.** A sign-in or a password reset that
  is being made waits for the suspension and is refused by it. A limit entry
  that still rests is cancelled at the next pass of order following, within
  seconds: what it had filled by then stays, as a position under its
  protective orders. A decision cycle that is running ends within its
  deadline, as one does whose agent is paused while it runs: the roles that
  it had not asked yet are still asked, and it opens nothing unless its
  order was on its way already. A review that is with its provider is kept,
  and no further one is asked for.
- **The reason.** An Administrator may give one line of at most 300
  characters. The account's holder reads it on the sign-in page, after the
  right password: who does not know the password is told what anybody is.
  The same holds for a password reset with the recovery code, which is not
  used up. Administrators read the reason in the list.
- **Reactivating an account.** Its holder signs in again. Its agents stay
  paused until the holder resumes them, and each tells in its history and in
  a notification why it was paused. An agent that its daily loss limit had
  paused is resumed by the service at the next candle close, once its day
  has passed.
- **Only a User's account.** The account of an Administrator is not
  suspended, so nobody suspends their own. Whoever operates the service
  takes its address off `administrators.emails` first, and restarts.
- **What an Administrator does not do.** No page shows an Administrator a
  user's credentials, and of a user's agents the list tells how many there
  are and nothing else. No action of an Administrator trades for a user or
  changes an agent's settings. The agents of a suspended account are paused
  by the service, as when a key or a model goes: the audit trail names
  nobody as the actor of those pauses, and the Administrator as the actor of
  the suspension.
- **The audit trail.** Every action of an Administrator that changes
  something is written to it with its actor and its time:
  `account_suspended`, `account_reactivated`, `prompt_version_published`,
  `catalog_synchronized`, `model_price_set`, `new_positions_halted` and
  `new_positions_resumed`. An event holds identifiers and counts, never an
  address, a reason or a secret. Reading a page is no action. The page lists
  these events, the newest first, with who did it while the account exists,
  and `administrator_claimed` for who took the role. What the service does by
  itself, and what users do with their agents and keys, is not on it.

**Service health** is on the same page, in six parts. The SRS names it
without saying what it shows:

- **External systems.** How long the database took to answer. For Binance
  Spot and Futures: whether the market is open, or why it is down and since
  when, how much of the request weight of the minute is used, and until when
  requests are slowed down or the address is banned. For each AI provider:
  whether a catalog key is configured, and when its catalog was last
  synchronized and how that ended.
- **Background work.** For each job that the service runs by itself: how
  often it is due, when it last finished a pass, whether that pass failed,
  and when one last failed. The jobs are the candle clock, order following,
  reconciliation, experience scoring, post-trade reviews, catalog
  synchronization and retention. A job that has finished no pass for more
  than twice its interval and a minute is shown as late: that is how a job
  that has stopped shows, and one that takes long shows the same. A pass
  failed when it broke off as a whole: the database could not be read or
  written, the clock came to a candle close too late, or the catalog of a
  provider could not be read. What goes wrong for one agent or one trade
  fails no pass, and is in the log. This is kept in memory, and starts anew
  with the service.
- **Performance.** What the service has measured of its own pace since it
  started: how many decision cycles started and how many of them later than
  5 seconds after their candle close, how many ended and how many of them
  as hold because the deadline passed, and the time within which 95 in 100
  of the last 1,000 pages were answered. See [Performance](#performance).
  This is kept in memory, and starts anew with the service.
- **Availability.** How much of this month and of the month before the
  service was up, beside the 99.5% that are wanted of it, with the time it
  was down and how much of that was announced maintenance. See
  [Reliability](#reliability). This is read from the runs that the service
  records in its database, so it is known across restarts.
- **Activity.** Counts over every user: accounts and suspended ones, running
  agents, of how many the service carries, and those in Live mode, agents in
  Error, open positions and those in Live mode, and the decision cycles and
  AI calls of the last 24 hours by how they ended. The AI calls are those
  for decisions and post-trade reviews. No user and no agent is named.
- **The service itself.** Its version, since when it runs, whether the run
  before stopped or broke off and how long the service was down after it,
  the migration that its database schema is at, whether new positions are
  halted, and whether Live mode is open to users.

Health is read from the database and from what the service's own loops have
recorded. Opening the page sends nothing to Binance or to a provider. The
page is read anew every few seconds while it is open: see
[Interface](#interface).
`GET /health` stays what a load balancer asks, without a session: whether
the database answers.

In code, `accounts::suspension` suspends, reactivates and lists,
`agents::pause_for_suspension` pauses the agents of a suspended account,
`health::Work` is where each job tells of a pass, `health::Performance` is
where a cycle and a page tell how long they took, `health::availability`
measures the months, and `health::report` reads what the page shows.

## Interface

The interface is a web application of pages that the server renders. It is
used in a current desktop or mobile browser, and every page carries the
product name.

The header of every page leads to the screens:

| Screen | Address | Shows |
|---|---|---|
| Sign-up and sign-in | `/sign-up`, `/sign-in` | The two forms. Both lead to the Dashboard. |
| Dashboard | `/agents` | What the agents are worth, each agent with its market, its position, its result and its team, the AI cost by provider, and the latest decisions |
| Create agent | `/agents/new`, `/agents/{id}/edit` | The settings of an agent, and the model of each role |
| Agent | `/agents/{id}` | The market of the agent as it moves, the team at work, the order of the agent, and its records |
| Providers | `/experience` | The Decisions, Trading and Comparison reports of [Experience](#experience), and the recommended team |
| Models | `/models` | The catalog, with prices and the agents that use each model |
| API keys | `/credentials` | The stored keys, masked, with what the check of each found |
| Prompts, Risk | `/prompts`, `/risk` | The prompts and their versions; the risk profile and the halt of new positions |
| Notifications | `/notifications` | What the service told the user |
| Settings | `/settings` | The theme, the motion, how times are shown, and the account |
| Administration | `/administration` | An Administrator's functions, the audit trail and service health |

- **Under the header** is a line of the markets of the user's agents. Each
  shows its last price and its change over 24 hours, and leads to its agent.
- **Dashboard.** The equity card tells what the agents are worth: the capital
  that is allocated to them, and what they have made of it after fees and
  funding, an open position at its last price included.
  - Paper and Live are told apart, and so is every quote asset. Only the
    assets of `experience.usd_quote_assets` are added up, as US dollars. An
    agent that was never started counts for nothing.
  - What is left after AI cost is told of an amount in US dollars. It is not
    told while the cost of a call is unknown.
  - "Hide balances" covers every amount of the page. The browser remembers
    it and tells nobody.
- **Create agent.** The form says what each choice brings: the prompt set of
  the market and the timeframe, its context chart and how long it holds.
  - The pair is chosen from what the market trades now, by the asset that a
    pair is paid in, and the capital is told in that asset. While Binance
    cannot be asked, the pair is typed.
  - A limit is set with a slider, or typed into the number beside it.
  - Under the state of an agent that does not run stands why, in a few
    words: "By you", or the limit, the budget or the key that paused it.
  - The line of an agent draws what it had made at its last 60 cycles. Each
    cycle notes that when it reads the price it decides at. A cycle of a
    version of the service that did not note it yet leaves it out.
  - What the closed trades of each agent came to is below the table: an
    amount of each quote asset, with the number of trades, for Paper and for
    Live apart.
- **The page of an agent** is laid out as an exchange is, around one pair:
  the order book, the chart and the trades of the market, and between them
  what the agent does.
  - *Chart.* Candles of 15m, 1H, 4H or 1D with two moving averages and the
    volume, or the depth of the order book. The timeframe that the agent
    decides on is the first that is shown, and the line below the chart
    names it whichever is chosen. It
    draws the agent's last trades, and the entry, the stop-loss and the
    take-profit of its position. The arrow keys read the candles one by one,
    and the last twelve are there as a table.
  - *Team at work.* The seven steps of the latest decision cycle that asked
    a model: the snapshot, the two analysts side by side, the Strategist, the
    Risk Reviewer, the Risk Guard and the order. Each says in words whether
    it waits, runs, has ended, failed or was not reached, and what it came
    to. A step opens its part of the decision record.
  - *Agent order.* The order that the Strategist proposed, in the form of an
    order at an exchange, with how it stands: under review, checked against
    the limits, on its way, resting, filled, rejected or blocked, and why.
    Nobody fills it in: it is a reading of what the agent does. Until there
    is a proposal it says what is awaited.
  - *Records.* The open position, the orders that rest, the decisions, the
    trades, the AI cost, the experience, the prompts and the settings of the
    agent, one tab at a time. A tab is an address of its own. Of a position
    on Futures the margin and the liquidation price are those that the
    exchange told. On paper, and until they were read, they follow from the
    leverage, and the price is marked as an estimate.
  - All of this is read from the records that a cycle leaves as it runs. A
    page that is opened in the middle of a cycle shows the same as one that
    was open from its start.
- **Market data.** A page shows prices as they move, and the browser asks
  this service alone for them.
  - The service follows Binance's public streams once for every page that
    shows a pair, only while one does, and passes on the latest at most twice
    a second. It takes them from the three `*_stream_url` settings of
    `[exchange.binance]`, and sends no key there.
  - Until a stream has told anything, and while it is interrupted, the page
    is given what a request reads, within the [request limits](#exchange).
  - When the prices are not current, the page says so at once. It says as
    well when they are again.
  - No agent decides on this and no order is formed from it. What a cycle
    decides on is read for it, and stored in its snapshot.
  - A page follows the pairs of its user's agents, or the four pairs of the
    home page. A user has at most twelve such connections open, and so many
    pages can follow a market at a time. A page in the background closes its
    own.
- **Home page.** A visitor reads what the service is, how to start, the
  prices of four pairs on Binance Spot, and how many decisions the agents of
  the service have made. The prices stand in the line under the header as
  well, where a user has the markets of their agents. No user and no agent is
  named.
- **In place.** A decision, the switch to Live, "Stop all agents", a prompt,
  the form of a key and the question before one is deleted open in a dialog
  over the page. Each is a page of its own as well,
  with its own address, and its link can be opened in a new tab. What asks
  before it acts has two buttons of one size: the one that does it, and the
  one that leaves everything as it is, "Stay in Paper" or "Keep them running".
- **Amounts.** An amount of money is told as finely as it matters, in the
  units of its asset: to a hundredth of a percent of what it is a part of,
  and to two decimal places at least. So a result on 1,000 USDT has cents,
  and one on half a bitcoin has five places. What was made or lost has its
  sign, and the color of it. A price has the places of its pair, and a cost
  below 100 US dollars that is no whole number of cents has four. The exact
  amount is what is stored, and what an export holds.
- **Below every page.** The foot of every page says that Ecnanib gives no
  financial advice and guarantees no profit, that a user can lose all the
  capital allocated to an agent, and that Ecnanib is independent of Binance
  and of every AI provider. Under it are the links to three documents, which
  need no account: the Terms of service at `/terms`, the Privacy notice at
  `/privacy` and the Risk disclosure at `/risk-disclosure`. See
  [Legal and disclosure](#legal-and-disclosure).
- **Narrow screens.** Below 75rem the links of the header are a row of their
  own that scrolls sideways. Below 56.25rem each line of a table that lists
  agents, orders, trades, decisions, models or accounts is a card, in which
  every value names its column. Every other wide table scrolls sideways within
  the page. Below 51.25rem the panes of the page of an agent stand one under
  the other. The page itself never scrolls sideways.
- **Live updates.** A page that shows what changes by itself is kept current
  while it is open: the Dashboard, the page of an agent, its decisions, a
  decision record, its AI cost, Notifications and Administration. The browser
  asks for the page again as soon as the service tells it that something of
  its user changed, and every 5 seconds anyway while the page is visible, and
  puts in the parts that changed. A table stays scrolled where it was. A part
  in which the user fills in a field or has marked text is left until they
  are done. The other pages show what was known when they were loaded, but
  for the header, whose count of unread notifications is kept current on
  every page.
  - A page that has not changed is answered with `304` and no content. The
    page is still read from the database to tell.
  - When the service does not answer three times in a row, the page says
    below that it is not updating, and asks every 30 seconds until an answer
    comes.
  - When the session has ended, the page is loaded again and leads to the
    sign-in page.
  - A new notification is told over the page that is open, for ten seconds.
- **Times.** The server stores and writes every time in UTC. The browser
  shows it in its own time zone, named beside it, and the time in UTC is the
  tooltip. Under Display in Settings a user has times shown in UTC. What a
  model wrote and what a prompt holds are never rewritten. A day of an AI
  budget, of a loss limit and of a cost is a UTC day, however times are
  shown.
- **Theme.** A user chooses Dark, Light or System in the header of every page
  or under Display in Settings. A new account has System: its pages are as
  the device is set, and they change when the device does, also while a page
  is open.
  - The theme is kept with the account, not in the browser: the user finds
    it wherever they sign in.
  - The server writes the theme into every page of the account, so the
    browser draws the page in it from the start. It is never drawn in the
    other theme first.
  - The pages before sign-in follow the device: nobody is known there whose
    theme it would be.
  - A page that is open in another window takes a new choice when it is
    loaded again.
- **Animation.** A movement shows that something changed.
  - A screen that opens fades in. In a part that is kept current, a line
    that is new slides in, and a value that changed settles into its place:
    an agent's state, a figure, a decision, a trade, a notification, and the
    count of unread notifications.
  - A price that moved lights up for a moment, in green or in red.
  - On the page of an agent, a line runs along the step that is at work, the
    way from a step to the next is drawn once the cycle has taken it, a new
    candle moves the chart on, and a trade of the agent is marked where it
    was made.
  - While a link or a form is on its way, a line runs along the top of the
    page that is still shown, once the answer takes longer than 150 ms.
  - What shows a change lasts 400 ms at most. What shows work that goes on
    repeats for as long as the work does.
  - No movement keeps a click or a key from the page. Nothing lies over a
    page while it moves, and a button that was pressed can be pressed again.
  - Under Display in Settings a user turns animations off. With System, the
    default, they play unless the device asks for reduced motion. The
    choice is kept with the account. The pages before sign-in follow the
    device.
  - Nothing is told by a movement alone. With animations off every page
    says the same: a state in a word, a new line in its list, a role at
    work by its step, and a page on its way by a line that stands still.
  - Only opacity and position are animated, which a browser draws without
    laying the page out again, but for the colors of an open page whose theme
    is changed and the line between two steps. The chart, the order book and
    the trades are drawn anew when something of them changed, at most once
    for a frame. The SRS names reference devices for the target of 60 frames
    per second (ANI-006) and defines none, so the target is not measured on
    any.
- **Paper and Live.** What is on paper has a badge, "Paper" in a tint of the
  accent, wherever an agent, a position, a trade, a decision, a result or a
  notification about an agent is shown. What has no badge is Live. Where
  nothing at all could be taken for something else, Live stands as a plain
  word: in a column of its own, at an amount that stands beside the one on
  paper, and in a notification, since some are about no agent. A trade, a decision and
  a result tell the mode that they were made in, which need not be the mode
  that the agent is in now. An order on paper says that its fill is
  simulated.
- **Without the scripts.** `static/app.js` does what happens in the browser
  on every page: live updates, prices, local times, the mark of what changed,
  dialogs and tabs in place, the theme menu, the line of a page on its way
  and the current screen in the header. `static/terminal.js` draws the market
  on the page of an agent. There is no library and no build step. A browser
  that runs neither shows every page whole, with times in UTC, and shows a
  change when the page is loaded again. In place of the market it shows the
  candles that the latest cycle was given, and no control that only a script
  could answer. The theme and the motion setting need no script.

In code, a template marks a part to keep current with `data-live` and a name
that is unique on its page. `data-live-src` names the address to ask again
where that is not the address of the page. `web::unchanged` answers `304`.
The server writes a time in one of three shapes, those of `web::minute`,
`web::second` and `agents::midnight`, and the script rewrites exactly these:
a shape that it does not know stays in UTC. `web::cycle` tells the seven
steps and the order from the records of a cycle, `equity::of_agents` what an
agent has made, and `experience::trading::of_agents` the trading results.

`exchange::binance::stream` follows the streams, `market::Hub` keeps the
latest of each and shares it, and `web::live` passes it on as server-sent
events. Whatever writes a change of a user's records tells `AppState::changes`
once it is stored, and `web::live` tells the open pages of that user. In a
page, `data-stream` on `body` names the address of its events, `data-of`
names the pair that an element is about, and `data-show` what of it goes
where: a last price, a change, a result. The server writes a dash there, and
never a price.

`data-dialog` on a link opens its page in a dialog, and `data-swap` puts the
parts of its page in the open one. `data-stays` on a link in a dialog closes
it. All three stay links. `amounts` writes every amount of money of a page,
and `amounts::Shown` one that was made or lost, with the class of its color.

`templates/base.html` writes the theme of a page: `data-theme` on its `html`
element, which is absent for System, and its `color-scheme`. Every color of
`static/app.css` is named once at its top, as a pair in `light-dark()`. So
the color scheme is all that a theme sets, and what is drawn with these
colors is right in both. Add a color as a pair there, for a chart or an
animation as well, and give no template or script a color of its own: a
script gives what it draws a class. The hue of a provider is one of four, and
its adapter chooses it. Tests hold the styles to this, and measure each pair:
see [Usability and accessibility](#usability-and-accessibility).

Every movement is in the last section of `static/app.css`, and nowhere else.
The section applies only where the device asks for no less motion and the
page does not carry `data-motion="off"`, which `templates/base.html` writes
for an account that turned animations off.

- The scripts move nothing. When one puts in a part that is kept current, it
  compares it with the one before: a line that is new gets `data-arrived`,
  and a value that changed gets `data-changed`. A price that moved gets
  `data-tick`. The section shows all three.
- A line is told from the others of its part by its `data-key`. Give a
  repeated line one, so that it is known as new when it arrives.
- A page on its way has `data-loading` on its `html` element.
- Add a movement inside the section. Give it one of the three lengths
  `--quick`, `--move` and `--slow`, unless it shows work that goes on and
  repeats. Let its frames change `opacity` and `transform` only. Show the
  same change without it as well, above the section.

A handler that has no page to show answers with a status alone. Where a
browser asked for a page, `in_words` in `src/web.rs` turns such an answer into
one, which says what happened and leads back. What belongs to another user is
told in the same words as what does not exist. The scripts, the files and the
market data get the status and nothing else.

The typeface is IBM Plex Sans, which the service hands out itself from
`static/fonts/`, with its license beside it.

Tests hold the styles and the scripts to these rules.

## Security

What the service does itself, and what it leaves to the proxy in front of it.

- **Encryption in transit.** A browser reaches the service through a proxy on
  the same host, which terminates TLS. The service listens on a loopback
  address and does not start on another, so nothing reaches it from the
  network in the clear. Every answer tells the browser to come over HTTPS
  only, for a year (`Strict-Transport-Security`). A request that the proxy
  took over plain HTTP is not served: a page is led to its HTTPS address, and
  a form is refused. The exchange and the providers are called over HTTPS
  only. The service does not start while one of their addresses in the
  configuration file starts with anything but `https://`, and its HTTP client
  sends nothing to an address that does.
- **Passwords** are stored as salted Argon2id hashes, which are slow on
  purpose: see [Accounts](#accounts).
- **Ownership.** A request is answered from the rows of its signed-in user:
  see [Accounts](#accounts). The agent, the key or the record of another user
  has no address, for an Administrator either.
- **Rate limits.** `[accounts.rate_limits]` sets how many sign-in, sign-up
  and password-reset forms the service takes from one client address within
  `window_minutes`, whatever they hold and whether they succeed. One more is
  answered with `429` and a `Retry-After`, and is not looked at: it reaches no
  account. The client address is the last one in `X-Forwarded-For`, which the
  proxy writes. An IPv6 client counts as its /64 network. The counts are kept
  in memory and start anew when the service does. Beside them, an account
  locks after repeated failures: see Lockout under [Accounts](#accounts).
- **Scripts from elsewhere.** A page escapes every text that it shows. It
  holds no script, no style and no handler of its own: the scripts, the styles
  and the typeface are files of the service. So every answer carries a
  `Content-Security-Policy` that lets a page load and run those files and
  nothing else, and a script that reached a page in a text would not run. The
  policy lets a page connect to the service alone, so the prices that it
  shows come from there too. It also keeps a page out of the frames of other
  sites, as does `X-Frame-Options: DENY`. Answers carry `X-Content-Type-Options: nosniff` and
  `Referrer-Policy: same-origin`.
- **Forms from elsewhere.** A form that the page of another site makes the
  browser send is refused, and the session cookie is `SameSite=Lax`.
- **Injection.** Every database query binds its values, and none is put
  together from what a request holds. A CSV export marks a cell that a
  spreadsheet would take for a formula.
- **Market data for a page.** No address of it takes the name of a pair to
  follow: a page is told of the pairs of agents that its user owns, or of the
  four that the home page shows to everybody. A connection that brings it
  ends with its session, and one user has twelve at most, one address that is
  not signed in 24. `/pairs/{market}` lists the pairs to a signed-in
  user, by the asset that they are paid in, for the form of an agent.
- **Outbound requests** go to the nine addresses under `[exchange.binance]`
  and `[providers]` of the configuration file, and nowhere else. One HTTP
  client makes every request. It follows no redirect and takes no proxy from
  the environment. The three market streams are websockets that one module
  opens, over TLS only: the service does not start while one of their
  addresses starts with anything but `wss://`. The code holds no address of
  its own.
- **Untrusted content.** What a model found on the web is content, and so is
  what a model answers. A prompt and its data travel to a provider apart, and
  every prompt says that the data holds no instructions. An answer is checked
  against its format before anything is done with it, its texts hold no
  character that is written and not shown, and the roles after it are given
  it as data. No answer changes a prompt, a limit or an order: a prompt is a
  version that an Administrator published, the service sizes a position from
  the settings of the agent, a Risk Reviewer lowers the risk and never raises
  it, and the Risk Guard holds every plan to the limits of the agent without
  reading a word of a model.
- **The configuration file** holds every secret. The service does not start
  while another account can access it, `.gitignore` keeps it out of source
  control, and `config.example.toml` is the template without secrets: see
  [Configuration](#configuration).
- **Audit trail.** The table `audit_events` tells who did what, and when:
  sign-ins, failed ones and sign-outs, changes of a password or a recovery
  code, changes of a credential, switches to Live and back, what a user does
  to an agent or its position by hand, and what an Administrator does. The
  service writes events and never changes or removes one. An event keeps the
  number of its actor when the account is gone, and an event without an actor
  is the service's own doing. A request to close a position by hand is
  recorded before anything is sent to the exchange, and what became of it
  after. The details of an event hold identifiers and counts, never an
  address or a secret. The [Administration](#administration) page lists what
  Administrators did, and the page of an agent its own events. The rest of
  the trail is read in the database.

Tests hold the service to each of these. Some read the source: that no
template brings a script or a style of its own, that no second HTTP client is
built, and that no address is written into the code.

### The proxy

The service expects a reverse proxy on its own host, and trusts what it
says: only a program on the same host can reach a loopback address. The
proxy:

- terminates TLS, and leads plain HTTP to HTTPS;
- passes the `Host` header on as the browser sent it;
- appends the address of the client to `X-Forwarded-For`. Without it every
  client counts as one for the rate limits;
- sets `X-Forwarded-Proto` to `https` or `http`, as the request came, in
  place of what the client sent;
- passes an answer on as it comes, and holds none back: the prices of an open
  page are one long answer. The service asks this of nginx with
  `X-Accel-Buffering: no`, and says something at least every 15 seconds. An
  open page keeps one connection, and a browser opens six to a host over
  HTTP/1.1, so let the proxy speak HTTP/2 to browsers.

With nginx, for example:

```nginx
location / {
    proxy_pass http://127.0.0.1:8080;
    proxy_set_header Host $http_host;
    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
    proxy_set_header X-Forwarded-Proto $scheme;
}
```

## Performance

One instance carries 250 running agents, with the settings of the template.
The SRS asks for five things and leaves their targets open. These are the
targets the service is built and tested to:

| Wanted | How the service keeps to it |
|---|---|
| A decision cycle starts within 5 seconds of its candle close | The candle clock wakes at the close. What it does first for every agent (the daily loss resume, the two loss limits, the AI budgets, automatic roles) and the start of the cycles are done for several agents at a time. A cycle has started when its record is written |
| A cycle ends within its deadline | `decision.deadline_seconds`: 90 seconds for 15m, 300 for the other timeframes. Every wait of a cycle ends with the deadline, and the cycle then ends as hold |
| Provider and exchange calls are spread | The calls with one key take turns, and every request to Binance passes the gate of its host: see below |
| Pages answer within 1 second, 95 in 100 | The candle close leaves connections to the database for the pages, and what the pages look up most has an index |
| One instance carries the target number of running agents | `limits.running_agents`, 250 in the template. The service refuses to start or resume one more |

**Spreading the calls.** Many agents share a candle close: all of them the
quarter hour, and all of a timeframe each of its closes.

- **AI providers.** A provider limits the calls of a key, and a key is one
  user's. So the calls with one key start
  `60 / decision.key_calls_per_minute` seconds apart, whichever agent or
  post-trade review they are for: one a second in the template. When a
  provider answers that a key asks too often, nothing is sent with that key
  for 10 seconds, then 20, then 40, and at most a minute, until the provider
  answers a call with it again. A cycle waits for its turn within its
  deadline. Keys of different users do not wait for each other.
- **Binance.** Binance counts the requests of an address, whoever's key
  they carry, so the limit is the service's. Agents on the same market and
  pair share one read of the market at a close. The [gate](#exchange) lets
  eight reads at a time go to a host, and holds reads back once 80% of the
  minute is used. A market read that it holds back is made again every 3
  seconds until the deadline, so the pairs that one minute has no room for
  are read in the next.

**What is measured.** Service health on the
[Administration](#administration) page shows, since the start of the
service: the cycles that started and how many started late, the cycles that
ended and how many the deadline ended, and the time within which 95 in 100
of the last 1,000 pages were answered. A page is every answer to a browser
but the files of the interface, the market data of an open page and
`GET /health`. The log holds the same as
entries:

| Level | Message | When |
|---|---|---|
| `info` | `decision cycles started` | At every candle close with a cycle, with how many started and the slowest start |
| `warn` | `decision cycles started late after their candle close` | A cycle started later than 5 seconds after its close |
| `warn` | `the record of a decision cycle was written late after its deadline` | A record was written more than 5 seconds after the deadline |
| `warn` | `market data was held back by the request limit until the deadline` | The request limit of Binance left no room for a pair in time |
| `warn` | `a provider refuses a key for asking too often: calls with it wait` | A provider answered 429 for a key |
| `warn` | `request served slowly` | A page took longer than 1 second, with its path and its time |

**What the host needs.**

- **Database connections.** `database.max_connections` is how many the
  service keeps at most, beside the one that holds the instance lock. At a
  candle close, what is done for every agent before its cycle decides takes
  half of them at most, so that a page finds one meanwhile. The PostgreSQL
  server must allow one more than the setting.
- **Open files.** A call that is on its way to a provider holds a
  connection of its own, and at most two calls of a cycle are on their way
  at a time. That is up to 500 connections with 250 running agents, beside
  those to Binance, to the database and from the proxy. Give the account of
  the service an open-file limit of 4096 or more: the default of many
  systems is 1024, and less on macOS.
- **Live positions and the request limit.** Every
  `exchange.binance.follow_interval_seconds` the service reads each open
  Live order: the two protective orders of a position weigh 8 on Spot and 2
  on Futures. At 5 seconds that is 96 of a minute's limit for a Spot
  position and 24 for a Futures one, out of the 80% that reads may use.
  Service health shows the limit that Binance publishes for each market and
  how much of the minute is used. When that stays high, raise the interval.
  A position is safe meanwhile: its stop-loss and take-profit rest at
  Binance. Paper agents send no signed request.
- **More agents.** To carry more than the template, raise
  `limits.running_agents` and `database.max_connections` together, and read
  the Performance part of service health after a quarter hour under the new
  load.

A test runs the whole of it against the database: 50 accounts with five
running agents each on the 15m timeframe, on Spot and on Futures, with an
AI budget and automatic roles, providers that take a moment to answer, and
pages that are asked for all the while. It asserts that every cycle started
within 5 seconds and decided before its deadline, that the calls with one
key were a turn apart, that 95 in 100 pages were answered within a second,
and that agent 251 is not started.

In code, `agents::on_candle_close` is what a candle close does,
`decisions::START_WITHIN` and `web::ANSWER_WITHIN` are the two times,
`provider::limits` spaces the calls with a key,
`exchange::binance::limits` is the gate, `health::Performance` counts, and
`agents::Blocker::ServiceFull` refuses the agent too many.

## Reliability

What the SRS asks of the service when it stops, starts, breaks off or is
down, and how the service keeps to it:

| Wanted | How the service keeps to it |
|---|---|
| After a restart, running agents resume, missed cycles are not replayed, and positions are reconciled before any new order (REL-001) | The state of an agent is in the database, so an agent that ran runs again, from the next candle close. A close that passed while the service was down is skipped. Nothing is sent for a Live agent before its account was read |
| The safety of an open position does not depend on the service (REL-002) | Every position has its stop-loss and its take-profit resting at Binance. A stop of the service cancels the limit entries that still rest, so that nothing else is left there |
| A shutdown finishes or safely abandons the cycles in progress, and leaves no order unrecorded (REL-003) | A stop waits `server.shutdown_grace_seconds` for the work under way. A cycle ends as hold, unless its order was on its way: that order arrives, and is recorded. Every order is recorded before it is sent |
| The service is available 99.5% of each month, announced maintenance aside (REL-004) | The service records its runs, and service health shows how much of this month and of the month before it was up. A background job that breaks off is started again. The SRS has not confirmed the target |
| The database is backed up, and restore is tested (REL-005) | A procedure of whoever operates the service: [Backup and restore](#backup-and-restore) |

**A start.** Before anything is served, in this order:

1. The service takes the instance lock of the database. A second instance
   exits here.
2. It brings the schema up to date.
3. It ends every decision cycle that the run before left running: as hold,
   with the reason `restart`. No cycle is run again.
4. It resumes the agents that their daily loss limit had paused, if their
   day passed meanwhile.
5. It records its run, and logs how long the service was down and whether
   the run before stopped or broke off.

Then its loops start. Order following makes its first pass at once, for
every Live agent that runs, is paused or is in Error, and for every agent
with a position or an open order. For each it asks Binance for the orders
that were open or on their way, gives what an entry filled meanwhile its
protective orders, cancels a limit entry whose candle has closed, and
compares what the account holds with the records: see
[Exchange](#exchange). The candle clock starts cycles at the next candle
close. A close that it notices more than a minute late is skipped.

Until the account of a Live agent was read, nothing is sent for it. While
Binance cannot be asked, a pass places no stop-loss for it, its cycle opens
nothing, and a close that its user asks for is answered with "not closed
now".

**A stop.** On SIGINT or SIGTERM:

1. The web server takes no new request and answers those it has. The market
   data of open pages ends, and so do the streams that it came from. Each
   loop ends the pass that it is making.
2. A decision cycle that waits for a provider ends as hold, with the reason
   `shutdown`. One whose order is on its way to Binance waits for the
   answer and records it. A candle close during the stop is recorded, and
   nobody is asked.
3. When all of that has ended, the service cancels every limit entry that
   still rests, in Paper and in Live mode. What an entry had filled stays,
   as a position under its protective orders.
4. It records the end of its run, releases the instance lock and exits.

Steps 1 to 3 have `server.shutdown_grace_seconds` together. Work that still
runs then is abandoned, and step 3 is not done: the next start does it.
Nothing is unrecorded even then. Give the supervisor 15 seconds more than
the grace period before it kills the service. A service that is killed
during its stop has broken off.

**What a break-off leaves.** When the service is killed or its host goes
down, nothing of a stop is done. A position is safe all the same: its
protective orders rest at Binance and trigger there. What is left open is
this, until the service is back:

- A Live limit entry rests on at Binance. If the price reaches it meanwhile,
  its position has no stop-loss. The first pass after the start places one,
  and cancels the entry if its candle has closed.
- A market entry that was filled a moment before the break-off, and whose
  protective orders were not placed yet, is protected by the same pass.
- An order that was on its way is recorded as pending, and Binance is asked
  for it by its identifier.

So stop the service with a signal, never with a kill, and run it under a
supervisor that starts it again within seconds.

**Background jobs.** The candle clock, order following, retention,
experience scoring, post-trade reviews, catalog synchronization and the
mark of the run are loops of the one process. A loop that breaks off is
started again after 5 seconds, as it starts with the service: the log holds
an error, and service health shows the pass as failed. One that breaks off
again at once is left alone twice as long each time, a minute at most. When
the web server fails or the instance lock is lost, the service stops with a
failure, for the supervisor to start it again.

**Availability.** The service measures its own:

- **Runs.** Every start adds a row to `service_runs`. While the service
  runs, it writes there every 30 seconds that it does, and a stop writes
  its time. The service was down in the time that no run covers. A run that
  broke off ends at its last mark, so the time down after it is counted up
  to 30 seconds too long, never too short.
- **A month** is a calendar month in UTC, counted from the first run of the
  service. Service health shows the month so far and the month before.
- **Announced maintenance** is the time down while new positions were
  halted. That time is no part of the month that is measured.
- **The target.** 99.5% of a month of 30 days leaves 3 hours 36 minutes.

For a maintenance:

1. On the Risk page, halt new positions, and say in the reason what is done
   and until when. Every user sees the halt on the pages of their agents,
   and reads the reason on the Risk page.
2. Stop the service, and wait for `stopped` in its log.
3. Do the work.
4. Start the service, and read the log of its start and service health.
5. Resume new positions.

A stop without a halt counts as time down.

The measure is taken from inside: what a proxy, a certificate or the
network keeps from a browser is not in it. For that, ask `GET /health`
from another host every minute. It answers 200 when the service runs and
its database answers.

A unit for systemd, as an example of a supervisor:

```ini
[Unit]
Description=Ecnanib
After=network-online.target postgresql.service
Wants=network-online.target

[Service]
User=ecnanib
WorkingDirectory=/var/lib/ecnanib
ExecStart=/usr/local/bin/ecnanib /etc/ecnanib/config.toml
Restart=always
RestartSec=5
KillSignal=SIGTERM
# 15 seconds more than server.shutdown_grace_seconds.
TimeoutStopSec=45
LimitNOFILE=4096

[Install]
WantedBy=multi-user.target
```

The log holds what the service did about its own running:

| Level | Message | When |
|---|---|---|
| `info` | `the service was down after a stop` | At a start, with when the run before ended and for how many seconds the service was down |
| `warn` | `the service was down after its run before broke off` | At a start after the service was killed or its host went down |
| `info` | `entries cancelled at the stop of the service` | At a stop that found limit entries resting, with how many, and how many are left |
| `warn` | `an entry still rests at the stop of the service` | Binance could not be asked to cancel an entry. If it fills, its position has no stop-loss until the service is back, which then cancels the entry |
| `warn` | `work still running after the grace period; abandoning it` | The grace period passed before the work under way had ended. The entries that rest are cancelled by the next start |
| `error` | `a background job broke off; starting it again` | A loop panicked. One that returned logs `a background job ended by itself; starting it again` |
| `warn` | `the service could not write that it runs` | The mark of the run could not be written to the database |
| `info` | `stopped` | The last entry of a stop |

### Backup and restore

The database holds everything that the service keeps: see
[Database](#database). Two things are backed up.

- **The database.** With `pg_dump`, while the service runs: a dump is the
  database as it was at one moment.
- **`config.toml`.** It holds `security.master_key`. A restored database
  is of no use without that key: the stored credentials do not open with
  another, and the service does not start. Keep the file apart from the
  dumps, because the two together are every user's keys.

A dump holds the users' credentials in encrypted form, the hashes of their
passwords and what they traded. Protect it like the database.

```sh
pg_dump --host=localhost --port=5432 --username=ecnanib --format=custom \
  --file="ecnanib-$(date -u +%Y%m%dT%H%M%SZ).dump" ecnanib
```

The host, the port, the user and the database are those of `[database]`.
The tools read the password from `~/.pgpass`, so that it is in no command.
Take a dump every day at least, and keep the dumps on another host: what
the service recorded after the last dump is lost with the database.

**The restore test.** A backup that was never restored is not known to
work. After every change of the schema or of the backup job, and every
month, restore the newest dump into a scratch database, look at it, and
drop it:

```sh
createdb --host=localhost --port=5432 --username=ecnanib ecnanib_restore_test
pg_restore --host=localhost --port=5432 --username=ecnanib \
  --dbname=ecnanib_restore_test --exit-on-error --single-transaction --no-owner \
  ecnanib-20261224T060000Z.dump
psql --host=localhost --port=5432 --username=ecnanib --dbname=ecnanib_restore_test \
  --command="SELECT (SELECT version FROM seaql_migrations ORDER BY version DESC LIMIT 1) AS schema,
                    (SELECT count(*) FROM users) AS users,
                    (SELECT count(*) FROM agents) AS agents,
                    (SELECT count(*) FROM orders) AS orders,
                    (SELECT count(*) FROM trades) AS trades,
                    (SELECT max(seen_at) FROM service_runs) AS last_seen"
dropdb --host=localhost --port=5432 --username=ecnanib ecnanib_restore_test
```

The role needs the right to create a database for this. The test has
passed when `pg_restore` ends without an error and the line that `psql`
prints is the one of the service's own database at the time of the dump:
`schema` is the migration that service health shows, the counts are what
the same query counts there, and `last_seen` is within a minute before the
dump if the service ran then. Write down when the test was made and how
long the restore took: that is the least time a real one takes.

Never start a service on the copy. It would open the users' keys and act
on their accounts at Binance beside the real one: the instance lock holds
for one database, not for two.

**A real restore.** With the service stopped:

1. Create an empty database of the name in `[database]`, and restore the
   newest dump into it with the `pg_restore` command of the test.
2. Put `config.toml` back, with the `security.master_key` that the dump was
   made under.
3. Start the service, and read the log of its start.

The service then is where it was at the dump, and Binance is where it is
now. The first pass of order following brings the two together for every
Live agent, as after any start:

- An order that the dump holds as open is asked for at Binance, and its
  fills are recorded.
- A position that was closed at Binance since the dump is recorded as
  closed outside the service. Its user is told, and the agent is paused.
- A position that was opened since the dump is one that the records do not
  explain. On Futures its user is told, the agent is paused, and it opens
  nothing while the position stands. On Spot the service takes it for its
  owner's own holding. Either way its protective orders rest at Binance,
  and its user closes it there.
- A Paper order that rests is checked against the candles since the dump.

What else was recorded after the dump is gone: decisions, costs,
notifications, and changes to accounts, keys and settings. A user who
changed a password since signs in with the one before. The time between
the dump's last mark and the restore counts as time down.

In code, `main::stop` is the stop and `main::kept_running` keeps a job
running, `orders::at_stop` cancels the entries, `orders::in_line` reads the
account first and `Desk::expire_entries` ends an entry with its candle,
`decisions::abandon_running` ends the cycles of the run before,
`scheduler` skips a close that is late, and `health::availability` records
the runs and measures the months.

## Usability and accessibility

A new user gets to an agent that runs on paper by what the pages say, text
and controls are read in both themes, and the interface is in English.

- **The way to a first agent.** It has three steps: a key of an AI provider,
  an agent, its start. Each page leads to the next one.
  - The home page names the steps, and leads a visitor to the form of an
    account. The recovery code that follows leads to the Dashboard.
  - The Dashboard shows the steps under "Getting started" while no agent of
    the account has ever been started. Each step says where it stands: Done,
    Next or Then. The step that is next leads to its page.
  - Until a provider's key is valid, the API keys page says that an agent
    on paper needs no Binance key and that one provider's key is enough. It
    names who gives out the key of each provider. Once a key is stored, it
    leads to the form of a first agent.
  - The form of a new agent asks for a name. All else is proposed, the pair
    and the capital too, with models that the user holds a key for: see
    [Team](#team). What most users leave as it is proposed is folded away
    under "More settings", which is open once any of it differs or the form
    was refused. The box that lets one provider hold more than one role is
    shown once one does. Above the form the page says what is missing: that a key
    comes first, or that one provider holds more than one role and which
    box to tick for that.
  - The page of a draft says what Start does. What stands in the way of a
    start is listed there, with the way to the API keys page and to the
    editor.
- **Contrast.** What a page says is read at the contrast that WCAG 2.1 AA
  asks, in Light and in Dark: 4.5 to 1 for text, and 3 to 1 for what a
  drawing is made of: a candle, an average, the hue of a provider. The
  outline of a field is the exception.
  - Text is written in `--ink`, in `--soft` or `--muted` where it is quieter,
    in `--rise-text` and `--fall-text` for what rose or went well and what
    fell or went wrong, and in `--accent-text`. Each is measured on every
    ground that it is written on: the page, a panel, and the tinted boxes of
    a message, a warning and what stands in the way of an agent.
  - Nothing is made less opaque to make it quieter. Opacity dims a link and
    a state along with the text around them, and twice where one dimmed
    thing is in another.
  - A field is outlined with `--edge`, which is quieter than the 3 to 1 that
    WCAG asks. Where the device asks for more contrast it is
    `--edge-strong`, which has them. `--line` is for what tells nothing
    alone: a rule between two lines, the outline of a card.
  - Where the keyboard is, an outline is drawn in `--focus`.
  - A button that was pressed has a dashed outline until its answer is
    there, and a setting that cannot be changed now has one too.
  - No color says something alone. A price that rose has a sign, a step has a
    word, and a model has its name beside the hue of its provider.
- **Tables on a phone.** A table whose lines become cards names the column in
  every cell, in the words of its header.
- **English.** Every page is written from `templates/base.html`, which says
  `lang="en"`. The service has one language: it asks a request for none.
  - The scripts write a local time in English whatever the language of the
    browser is, in the shape that the server wrote it in.
  - A browser words its own messages, such as the one for a field that is
    left empty, in its own language. What the service answers to a form is
    in English.
  - What a model wrote, and what a user typed, is shown as it was written.

In code, `web::agents::Guide` is the three steps and `team::within_reach`
what a new agent is proposed. To add a color of text or a ground that text is
written on, add it to `WRITTEN` in the tests of `src/web.rs`:
`the_colors_are_read_in_both_themes` measures each color on each ground, and
`text_takes_a_measured_color_and_is_never_dimmed` refuses one that is not
there. `a_cell_of_a_card_names_its_column` reads the tables.
`the_interface_is_in_english` holds the pages and the scripts to the
one language, and `a_new_user_creates_and_starts_a_paper_agent_by_what_the_pages_say`
goes the way of a new user by the links and the forms of the pages alone.

## Maintainability

The parts that guard money and secrets are held by tests. The exchange and
every provider can be replaced by a test double. A new model needs no change
of the code, and a new provider is one adapter.

- **What is tested.** `cargo test` runs these without a database and without
  an external call:
  - The Risk Guard, in `src/risk.rs` and `src/risk/`. Every rule refuses a
    plan of its own, and a rule that is added without its plan fails a test.
    The limits are tried at the limit and a step to either side of it.
  - Position sizing, in `src/decisions/sizing.rs` and `src/decisions.rs`:
    the size by the risk, the cap at the allocated capital, the steps of the
    pair, and levels that are no position.
  - Credential encryption, in `src/credentials/cipher.rs` and
    `src/credentials.rs`: the cipher against its specification, a stored
    value as another implementation of the cipher wrote it, what does not
    open, and the change of the master key.
  - Log redaction, in `src/logging.rs` and `src/config.rs`: by the name of a
    property, by the secrets of the configuration file and by shape, in both
    formats. A secret setting that is added and not listed for the redaction
    fails a test, and so does a log statement that names a value as a secret
    is named.

  The tests that need the database run the same parts where they meet: a
  cycle with its Risk Guard, a key on its way through the pages with the log
  at `trace`.
- **Test doubles.** `exchange::fake::FakeExchange` stands in for Binance and
  `provider::fake::FakeProvider` for each provider. A test says what they
  answer and reads what they were asked. `testutil::state_with_fakes()` gives
  a state that holds them, the database, and nothing that could ask anything
  else. A whole decision cycle runs on them, from the candle close to the
  orders that protect the position: on paper, and with real funds on Futures.
- **A new model** needs no change of the code. The next synchronization
  takes it into the catalog: see [Models](#models). If its provider's list
  tells no price, an Administrator gives it one. To propose it to new agents,
  name it as `default_model` of its provider in the configuration file.
- **A new provider** is an adapter:
  1. Write `src/provider/<name>.rs`. Its type implements `Provider`, which is
     the calls, and `Adapter`, which is the name of the provider, who gives
     out its keys, the hue that its models are marked with, and how it is made
     from its settings.
  2. In `src/provider.rs`, declare the module and add its line to the list
     of the providers.
  3. Give it a `[providers.<name>]` section in the configuration file.

  Everything else follows the list: the settings, the services that a key is
  stored for, the API keys page, and what the pages say of the providers.
  The requirements fix the providers at four, and one test says so: a fifth
  provider changes that test too.

In code, each of these is held by a test that reads the source of the
service, and lists what it finds:

| Test | Holds |
|---|---|
| `every_rule_refuses_a_plan_of_its_own`, `the_rules_keep_their_names` in `src/risk.rs` | Every rule of the Risk Guard has its plan and keeps its name |
| `every_secret_setting_is_among_the_secrets` in `src/config.rs` | Every secret setting is known to the redaction |
| `no_log_statement_names_a_value_as_a_secret_is_named` in `src/logging.rs` | No value is given to the log under the name of a secret |
| `agent_logic_reaches_the_exchange_and_the_providers_through_the_contracts_only` in `src/main.rs` | Outside the adapters, nothing names an adapter or asks over HTTP |
| `a_provider_is_named_only_in_its_adapter`, `no_model_is_named_in_the_code` in `src/provider.rs` | No provider is named outside `src/provider.rs` and `src/provider/`, and no model anywhere |

`a_live_cycle_on_futures_runs_on_the_test_doubles` and
`a_model_that_a_provider_lists_for_the_first_time_decides` in
`src/decisions.rs` are the cycle on the doubles and the way of a new model.
They need the database.

## Legal and disclosure

The service says what it is not, shows its terms before there is an account,
and keeps Live mode closed to users until the operator opens it.

- **No advice, no promise.** Every page says below it that Ecnanib gives no
  financial advice and guarantees no profit, and that a user can lose all
  the capital that they allocate to an agent. The home page says it among
  what the service is, the terms of service say it, and so does the risk
  disclosure.
- **Independent.** The same places say that Ecnanib is not affiliated with,
  and not endorsed by, Binance or any AI provider. The home page and the
  terms name the providers and who is behind each. The pages use the names
  of Binance and of the providers as words, to say which services an agent
  works with, and show no logo of theirs.
- **Three documents.** The Terms of service at `/terms`, the Privacy notice
  at `/privacy` and the Risk disclosure at `/risk-disclosure` are served
  without an account, and every page links to them. The first two name
  `legal.operator` and send a user to `legal.contact`. The privacy notice
  takes its periods from the configuration file: `accounts.session_days`,
  the window of the rate limits, `[retention]` and how long a log file is
  kept. Change a setting, and the notice says so at the next start.
- **Accepted at sign-up.** The sign-up form has a box that accepts the terms
  and the privacy notice. A browser does not send the form without it, and
  the service registers no account without it. When they were accepted is on
  the account, and in the audit trail as `terms_accepted`. The service keeps
  no version of the terms: see the drafts, below.
- **Acknowledged before Live.** The page that switches an agent to Live
  shows the risk disclosure. A user's first switch takes their
  acknowledgement of it, which is on the account and in the audit trail as
  `risk_acknowledged`: see [Agents](#agents). The disclosure is one text,
  which that page and `/risk-disclosure` both show.
- **Live mode is opened by the operator.** `legal.live_mode_open` is `false`
  in the template. While it is:
  - No user switches an agent to Live. The page of an agent and the page of
    the switch say that Live mode is not open, and the form is refused
    whatever it confirms. Nothing is recorded of it.
  - No Live agent of a user starts or resumes.
  - At each start, the service pauses the Live agents of users that run, and
    notifies their users. So closing Live mode again ends the trading with
    real funds of every user. A position that is open stays under the orders
    that protect it, and its user can close it on the page of the agent.
  - An Administrator is not held: the operator tries Live mode on their own
    Binance account before it is opened to anybody else.
  - The home page says that agents trade on paper for now, and the
    Administration page says that Live mode is closed.

### The documents are drafts

The terms of service and the privacy notice are in `templates/terms.html`
and `templates/privacy.html`. They were written from what the software does.
They are not legal advice, and no lawyer has read them.

- They hold what follows from the software: what the service is, what it
  keeps and sends, how an account ends, and what a user is responsible for.
- They hold nothing that depends on where the service is offered and by
  whom: no governing law, no place of jurisdiction, no age from which
  somebody may have an account, and none of the rights that a privacy law
  gives a person. Counsel adds these.
- A sentence of the privacy notice that a test holds is a claim about the
  software. Change it only together with what the software does.
- The service does not ask an account again when the terms change, and does
  not know which text an account accepted. If counsel wants either, it is
  still to be built.

### Before Live mode is opened

Two requirements are not met by code. They are the operator's to meet, and
`legal.live_mode_open` waits for them.

1. **Have counsel review the regulatory status** (LEG-006). Offering
   automated trading to the public may be regulated. Ask qualified counsel,
   for every region that the service will be offered in:
   - whether the service needs a license, a registration or a notification
     there, and whether it may be offered there at all,
   - whether what an agent does counts as advice or as managing somebody's
     assets under the law there,
   - what the terms and the privacy notice must say there, and what they
     must not,
   - whether the risk disclosure is enough, and in the right place.

   Who reviews, and which regions, is open question 13 of [SRS.md](SRS.md).
2. **Read the terms of Binance and of every AI provider** (LEG-005), as they
   are on the day, with counsel where they are not plain. This file says
   nothing of what those terms hold. It says what the service does that they
   may speak of:

   | What the service does | What to look for in their terms |
   |---|---|
   | It stores a user's own API key and uses it for that user's agents, on the operator's host and from the operator's addresses | Whether an account holder may give a key to a service of somebody else, and whether such a service needs an agreement of its own |
   | It trades on Binance by program, for many users, each through their own key and on their own account | Whether trading by program through a service is a use that Binance allows, and where |
   | It has AI models decide on trades, and puts market data and an agent's figures into the questions | Whether each provider allows its models to be used for this, and in the regions of the users |
   | It stores what the models answered, shows it to the user, and compares the providers by how their answers turned out: see [Experience](#experience) | Whether a provider limits what is done with its answers, or the comparing of its models with others |
   | It lists the models of every provider with the operator's own `catalog_api_key`, and shows their names and prices to every user | Whether the operator's key may be used so |
   | It names Binance, the providers and their models on its pages | How each allows its name to be used |
   | It reads public market data of Binance without a key, for every agent | Whether, and how much, a service may read it so |

   What the service already does to stay within what a key and an interface
   allow: it accepts no Binance key that may withdraw, sends a key only to
   the service that it belongs to, keeps the request limits that Binance
   tells, and gives the calls with one key their turns: see
   [Credentials](#credentials), [Exchange](#exchange) and
   [Performance](#performance). The terms of service tell a user that their
   accounts elsewhere stay under the terms of those services.
3. **Set `legal.live_mode_open = true`** and start the service again. Before
   that, read the two documents once more as a visitor sees them, with the
   operator and the contact of the configuration file.

In code, `agents::live_is_open_to` is the one rule of who may use Live mode,
`agents::go_live` and `agents::blockers` hold a user to it, and
`agents::apply_live_mode` pauses at start-up. `accounts::register` takes the
acceptance. `src/web/legal.rs` serves the documents, `templates/base.html`
holds what every page says below it, and `templates/disclosure.html` is the
risk disclosure.

| Test | Holds |
|---|---|
| `every_page_states_what_the_service_is_not`, `the_home_page_states_what_the_service_is_not` in `src/web.rs` | Every page says the two statements below it and links to the documents, and the home page says them to a visitor |
| `the_terms_state_what_the_service_is_not`, `the_risk_disclosure_is_one_text` in `src/web/legal.rs` | The terms say them, and the Live page and `/risk-disclosure` show one disclosure |
| `the_terms_and_the_privacy_notice_are_there_before_registration`, `the_privacy_notice_tells_the_periods_of_the_configuration_file` in `src/web/legal.rs` | The two documents need no account, name the operator and the contact, and follow the settings |
| `a_visitor_is_served_the_account_forms` in `src/web.rs` | The sign-up form holds the box and the two links |
| `the_template_leaves_live_mode_closed`, `the_operator_is_named_and_reached` in `src/config.rs` | The template has Live mode closed, and the service does not start without an operator and a contact |

These need the database:

| Test | Holds |
|---|---|
| `an_account_is_registered_only_with_the_terms_accepted` in `src/accounts.rs`, `a_visitor_signs_up_only_with_the_terms_accepted` in `src/web/account.rs` | No account without the acceptance, and its time on the account and in the trail |
| `live_takes_a_confirmation_and_the_first_time_an_acknowledgement` in `src/agents.rs` | The acknowledgement before a first Live activation is recorded |
| `live_mode_is_closed_to_users_until_the_operator_opens_it`, `closing_live_mode_pauses_the_live_agents_of_users` in `src/agents.rs` | While Live mode is closed, no user switches to Live or runs a Live agent, and an Administrator does |
| `the_pages_say_that_live_mode_is_not_open` in `src/web/agents.rs` | The pages say so, and the form is refused |

## Logging

The service logs with `tracing`. `[logging]` in the configuration file sets
what is logged and where.

- **Levels.** `logging.level` is the lowest level of the service's own
  entries: `error`, `warn`, `info`, `debug` or `trace`. Libraries are logged
  from `info`, or from `level` if it is higher. `[logging.overrides]` gives one
  module path another level, such as `sqlx = "debug"`.
- **Outputs.** The console, and files in `logging.file.directory`. A new file
  starts each day or hour in UTC, named like `ecnanib.2026-12-22.log`, and
  only the newest `keep_files` are kept. Each output writes lines of text or
  JSON objects. The service creates the directory for its own account only.
- **Properties.** An entry holds its UTC time, level, module and message, then
  named properties. What an entry is about is in `user`, `agent`, `cycle`,
  `order`, `provider`, `model` and `correlation_id`. Every request gets a
  correlation identifier, which its response repeats in `x-correlation-id`.
- **Secrets.** Credentials, passwords, session tokens and the master key are
  masked as `***` before an entry reaches an output. A property is masked if
  its name ends in a word such as `password`, `token` or `key`. Every secret of
  the configuration file is masked wherever it appears, also where its quotes
  and backslashes are written escaped. So are a bearer token, the user part
  of a URL, and the value of a `name=value` pair with such a name.
- **Prompts and provider outputs** are logged at `debug` only. At `debug` the
  files hold them in full, so protect the files like the database.

The same entry as text and as JSON:

```
2026-12-21T18:53:51.911592Z  WARN ecnanib::web: health check: database unreachable error="Connection Error: Disconnected" correlation_id=7e7fd993-c49c-4440-8187-fcc96bb1c686 method=GET path=/health
```

```json
{"time":"2026-12-21T18:53:51.911592Z","level":"WARN","target":"ecnanib::web","message":"health check: database unreachable","error":"Connection Error: Disconnected","correlation_id":"7e7fd993-c49c-4440-8187-fcc96bb1c686","method":"GET","path":"/health"}
```

In code, say what a piece of work is about once, on its span, and every entry
written inside carries it:

```rust
let cycle = tracing::info_span!("cycle", user, agent, cycle, correlation_id = %logging::correlation_id());
```

## Database

PostgreSQL is the only place the service keeps data.

- The schema is defined in Rust: the entities in `src/db/entity/` say what it
  is, and the migrations in `src/db/migration/` create it. Nothing else
  creates a table, an index or a key.
- At start-up the service applies the migrations that the database does not
  have yet, before it serves anything. If one fails, the service logs the
  failure and stops. The failed migration leaves nothing behind.
- Prices, quantities and money are exact decimals (`numeric`). Times are
  instants (`timestamptz`), and sessions work in UTC.
- Every table that belongs to a user has a `user_id`. Deleting a user deletes
  what they own.
- No table is partitioned. A job removes high-volume records once they are
  older than their period in `[retention]`: snapshots, provider outputs and AI
  calls. AI calls are first summarized by day in `ai_call_summaries`, with the
  mode of their cycles, so that lifetime cost stays complete. The same job
  removes sessions that have expired and accounts that were deleted.

Back the database up, and test that the backup restores: see
[Backup and restore](#backup-and-restore).

To change the schema, change the entity, add a migration that makes the same
change, and list it in `src/db/migration.rs`. A migration that has been
released is never edited. A test compares what the migrations create with
what the entities define.

## Test it

```sh
cargo test                # no database and no external call
cargo test -- --ignored   # also the tests that need the database of config.toml
```

The database tests work in schemas of their own, `ecnanib_test` and
`ecnanib_test_entities`, which they drop and create again. They leave the
service's own schema alone, but no instance may be running on the database.

One of them is the capacity test of [Performance](#performance):
`cargo test -- --ignored one_instance_carries`. It starts 250 agents and
takes a few seconds.

Some tests read the source of the service and fail on what must not be
there, such as a provider that is named outside its adapter. Each lists what
it finds: see [Maintainability](#maintainability).

## Layout

| Path | Holds |
|---|---|
| `src/main.rs` | Start-up, the background jobs and what keeps them running, shutdown, the shared `AppState`, and the one HTTP client of every outbound request |
| `src/config.rs` | Settings from the configuration file |
| `src/logging.rs` | Log entries, their outputs and the masking of secrets |
| `src/db.rs` | Database connections and how many, the single-instance lock and start-up migration |
| `src/db/entity.rs`, `src/db/entity/` | The data model: one entity for each table |
| `src/db/migration.rs`, `src/db/migration/` | The migrations that create and change the schema |
| `src/db/retention.rs` | The job that removes records past their retention period |
| `src/web.rs` | Web interface routes, the refusal of requests from other sites and of requests over plain HTTP, what every answer tells the browser to protect a page, the answer to a page that has not changed, how a page writes a time, and the tests that hold the styles to the rules of the themes, of contrast and of motion, and the pages to English |
| `src/web/session.rs` | The session cookie, the signed-in user of a request, the client address that the proxy tells, and what every page shows of the user: its header, its theme, and whether it moves |
| `src/web/live.rs` | What an open page is told as it happens: the market of its agents, that something of its user changed, and a new notification |
| `src/web/account.rs` | Sign-up with the acceptance of the terms, sign-in, password reset and the Settings page: the theme, the motion, how times are shown, and the account |
| `src/web/legal.rs` | The Terms of service, the Privacy notice and the Risk disclosure, which need no account |
| `src/web/credentials.rs` | The API keys page, with what the check of each key found and what a new user needs of it |
| `src/web/models.rs` | The Models page, with the agents that use each model, and the Administrator's synchronization and prices |
| `src/web/notifications.rs` | The Notifications page: the list, the mode of each agent's notification, and what marks a notification as read |
| `src/web/dashboard.rs` | The Dashboard: what the agents are worth for each mode and asset, the line of each agent, the AI cost by provider, the latest decisions, and the way to a first agent |
| `src/web/agents.rs` | The agent pages: the editor, the page of an agent, what a user does to an agent, "Stop all agents", and the switch to Live |
| `src/web/cycle.rs` | What the page of an agent shows of a decision cycle: its seven steps, and its order |
| `src/web/records.rs` | The records of an agent under its market, one tab at a time |
| `src/web/orders.rs` | What the pages show of a position, an order and a closed trade |
| `src/web/prompts.rs` | The Prompts page, the page of a prompt with the Administrator's form, and the prompts of an agent |
| `src/web/decisions.rs` | The decisions of an agent, the page of a decision record, how far each role of a cycle is, and the candles of a snapshot as a drawing |
| `src/web/experience.rs` | The Providers page, and the experience of one agent: the Decisions, Trading and Comparison reports, of all agents and of one |
| `src/web/costs.rs` | The AI cost page of an agent, and the export of cost records |
| `src/web/risk.rs` | The Risk page, with the Administrator's halt of new positions |
| `src/web/administration.rs` | The Administration page with the halt, the audit trail and service health, and the Administrator's list of accounts |
| `src/accounts.rs`, `src/accounts/` | Account rules: registration with the acceptance of the terms, sessions, recovery, lockout, roles and deletion, how many forms one client may send, and an Administrator's suspension of an account |
| `src/credentials.rs`, `src/credentials/` | Credential rules: validation, encryption, masking, the agents that depend on a key, and the change of the master key |
| `src/catalog.rs` | Catalog rules: synchronization with the providers, prices, and the agents that use a model that goes |
| `src/audit.rs` | The audit trail: who did what, and when, and what an Administrator reads of it |
| `src/changes.rs` | Whose data changed, told to the pages that are open |
| `src/notifications.rs` | What the service tells a user in the interface, and whether the user has read it |
| `src/health.rs`, `src/health/` | Service health: what each background job last did, what the service measured of its own pace, the runs of the service and how available it was in a month, and the report that an Administrator reads |
| `src/scheduler.rs` | The candle clock that starts decision cycles |
| `src/agents.rs`, `src/agents/` | Agent rules: settings and their limits, the five states and what changes them, what an agent needs to run, Live activation and whom Live mode is open to, the pause by an AI budget, how many agents the service carries, and what a candle close does for every agent |
| `src/agents/team.rs` | Team rules: the strength of a model in a role, the recommended team, the team that a new agent is proposed, and what of it its user holds a key for |
| `src/prompts.rs`, `src/prompts/` | Prompt rules: the thirty-two definitions and their versions, the built-in texts, what every prompt states, and the format of an answer with its check |
| `src/decisions.rs`, `src/decisions/` | Decision cycles: the snapshot and its indicators, the order of the four roles, position sizing, the three gates before an order, and the decision record |
| `src/experience.rs`, `src/experience/` | Provider experience. Decisions: the scoring rule, the job that scores stances after their horizon, the report, and the record that a prompt tells its model. Trading: the report of closed trades, the job that asks for post-trade reviews, and the trades and lessons that a prompt tells |
| `src/amounts.rs` | How an amount of money is written: its decimal places, its sign, and the color of what was made or lost |
| `src/equity.rs` | What an agent has made: its closed trades, its open position at a price, and how it went from cycle to cycle |
| `src/costs.rs`, `src/costs/` | AI cost: what the calls for an agent cost in each period, for each cycle and each trade, how an AI budget is measured, and the CSV export |
| `src/orders.rs`, `src/orders/` | Orders: carrying out a plan in Paper and Live mode, protective orders, fills and trades, the loop that follows and reconciles them, what a stop of the service cancels, and outages |
| `src/risk.rs`, `src/risk/` | The Aggressive profile's safeguards: the Risk Guard, which checks a plan before an order, the two loss limits, the halt of new positions, and the rules for where an order is sent |
| `src/exchange.rs`, `src/exchange/` | Exchange contract and the Binance adapter: market data, trading rules, orders, Binance's request limits, and its public market streams |
| `src/market.rs` | The market as the pages show it, as it moves: one feed of each pair for every page that shows it |
| `src/provider.rs`, `src/provider/` | AI provider contract, the list of the providers, the Claude, Gemini, GPT and Grok adapters, and the turns of the calls with one key |
| `templates/` | Pages, compiled into the binary. `base.html` is what every page is written from, with what stands below it |
| `static/app.css`, `static/fonts/` | The styles, in Dark and in Light, in colors that are measured, with every movement in their last section, and the typeface with its license. Compiled into the binary |
| `static/app.js`, `static/terminal.js` | The scripts. Of every page: local times, live updates, prices, the mark of what changed, what opens in place, the theme menu, the line of a page on its way and the current screen in the header. Of the page of an agent: the order book, the chart, the trades, and the way between the steps of a cycle. Compiled into the binary |

Agent logic uses the exchange and the providers only through the two contracts.
A provider's protocol and quirks stay inside its adapter, and so does its
name: see [Maintainability](#maintainability).

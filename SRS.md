# Ecnanib — Software Requirements Specification

| | |
|---|---|
| Product | Ecnanib, AI cryptocurrency trading agents |
| Document | SRS.md |
| Version | 0.3, draft for review |
| Date | 2027-01-02 |

## 1. Introduction

### 1.1 Purpose

This document states what Ecnanib must do and the constraints it must meet. It is written for the product owner, designers, developers and testers.

It prescribes no technology stack. The only technologies it names are the ones the product brief itself fixes, and they appear as constraints in section 6.

### 1.2 Scope

Ecnanib is a free, hosted web service in which a registered user creates AI trading agents.

- Each agent trades one cryptocurrency pair on the user's own Binance account, on the spot or the futures market.
- Each agent works on one timeframe: 15 minutes, 1 hour, 4 hours or 1 day.
- Each agent's decisions are made by four AI providers (Claude, Gemini, GPT and Grok) working together, each in the role that suits its strengths.
- Users bring their own exchange and AI provider keys, which the service stores encrypted.
- The service measures what each provider costs, how well it decides and how well it trades, down to the actions it chooses and the entries, stop-losses and take-profits it sets.

The service is used through its web interface. An Android app goes with it: a user signs in to it with the same account and sees their agents (4.4).

### 1.3 Definitions

| Term | Meaning |
|---|---|
| Agent | An automated trader a user configures: one Binance market type, one trading pair, one timeframe and one provider team. |
| Provider | An AI model family: Claude, Gemini, GPT or Grok. |
| Model | A specific model of a provider, listed in the catalog. |
| Role | A responsibility within a decision (Table 2). |
| Decision cycle | One evaluation by an agent, made at a candle close. |
| Timeframe | The candle length an agent works on: 15m, 1H, 4H or 1D. |
| Market type | Spot or Futures. |
| BYOK | Bring your own key: the user supplies their own exchange and provider keys. |
| Paper, Live | Simulated orders, or real orders on the user's Binance account. |
| Risk Guard | The system's own fixed checks on every order, independent of any AI output. |
| Experience | A provider's accumulated, measured record of decisions and their actions, of trades, and of the entries, stop-losses and take-profits of positions. |
| R | The price distance between a position's entry and its initial stop-loss: the planned risk of the trade. Moves and results are stated as multiples of it. |
| Excursion | The largest move of the price against an open position (adverse) or in its favor (favorable). |
| Follow-up window | The time after a position closes, or after an entry proposal opens no position, in which the system keeps measuring the price. |
| Action | What a decision does: open long, open short, close, adjust protective orders or hold (DEC-007). |
| Verdict | The Risk Reviewer's answer to a proposal: approve, approve with reduced risk or reject (DEC-008). |
| Situation | What the agent holds when a decision is made: no position, a long position or a short position. An agent holds one position at most (assumption). |
| Decisive move | A move of the price, from the price at a decision, of at least a set multiple of the volatility measure in the snapshot (ACX-003). |

### 1.4 Conventions

- **Shall** marks a mandatory requirement, **should** a recommended one and **may** an optional one.
- Every requirement has a stable identifier of the form `AREA-nnn`.
- **TBC** marks a proposed value that the product owner still has to confirm.
- **(assumption)** marks something the brief did not state. Assumptions are listed in 2.4 and questioned in section 11.

## 2. Overall description

### 2.1 Product perspective

Ecnanib is a standalone service. Its clients are the user's browser and the Android app (4.4), which reads the service through a programming interface (5.1). It depends on two kinds of external system: Binance, for market data, account data and orders; and the four AI providers, for model lists and decisions.

One decision cycle runs as follows:

1. A candle of the agent's timeframe closes.
2. The system assembles a market snapshot.
3. The Market Analyst and the Sentiment & News Analyst each assess the situation.
4. The Strategist proposes an action.
5. The Risk Reviewer approves, reduces or rejects the proposal.
6. The Risk Guard checks the result against fixed limits.
7. Orders go to Binance, or are simulated in Paper mode.
8. The system records the decision, its cost and each provider's experience.

### 2.2 User classes

| Class | Description |
|---|---|
| User | Registers, supplies their own keys, and creates and runs their own agents. |
| Administrator | Operates the service: prompts, catalog, user accounts and the service-wide halt. Has no access to user credentials (assumption). |

### 2.3 Operating environment

- Current desktop and mobile web browsers.
- For the Android app, Android 10 or later.
- One application instance and one PostgreSQL database, hosted by the operator (section 6).
- All internal times in UTC.

### 2.4 Assumptions added to the brief

1. "Futures" means USDⓈ-margined perpetual contracts on Binance's global platform.
2. An agent trades exactly one pair.
3. "Decision experience" and "trading experience" mean each provider's measured track record, shown to the user and fed back into prompts and role assignment (3.10, 3.11).
4. "Aggressive" is the product's single trading posture, bounded by fixed limits (3.8).
5. Paper mode, the Risk Guard and the rejection of keys that can withdraw are added as safeguards.
6. An Administrator role exists for operating the service.
7. The catalog is synchronized with the provider keys that Administrators store as their own. For the catalog they list models only.
8. The interface is in English.
9. "Entry experience", "stop-loss experience" and "take-profit experience" mean each provider's measured record on the three prices set for a position: where it was entered, where its stop-loss stood and where its take-profit stood. They are shown to the user and fed back into prompts in the same way as the experience of assumption 3 (3.12 to 3.14).
10. "Decision experience, action" means each provider's measured record on the action of each decision: what it proposed to do, whether that was carried out, and what the price did next. It extends the decision experience of assumption 3, which scores stances, and is shown to the user and fed back into prompts in the same way (3.15).
11. An agent holds one position at most. With no position its actions are open and hold. With a position they are close, adjust protective orders and hold. A proposal outside these is an invalid output (3.15, DEC-004).

### 2.5 Dependencies

- The availability, limits and terms of the Binance and AI provider interfaces.
- Users who hold a funded Binance account and a paid account with each AI provider they use.

### 2.6 Product risks

- **No assurance of profit.** Public real-money tests of AI trading agents have mostly ended in losses. The safeguards of 3.8 and Paper mode are therefore mandatory, not optional.
- **Secrets in one file.** With no vault, the master encryption key lives in the configuration file and is a single point of compromise (8.1).
- **Regulation.** Offering automated trading to the public may be regulated and needs legal review (8.6).
- **External change.** Providers and the exchange can change models, prices, limits and terms at any time.

## 3. Functional requirements

### 3.1 Accounts and access

| ID | Requirement |
|---|---|
| ACC-001 | A visitor shall be able to register a user account with an email address and a password. |
| ACC-002 | A user shall be able to sign in, sign out, change their password and reset a forgotten password. |
| ACC-003 | The system should offer two-factor authentication and should require it before a user's first Live activation (TBC). |
| ACC-004 | A user shall see and control only their own agents, credentials, records and settings. |
| ACC-005 | The system shall have no tenant, organization, workspace or team concept, and no sharing between users. |
| ACC-006 | The system shall support two roles, User and Administrator. Administrators shall be designated in the configuration file. |
| ACC-007 | A user shall be able to delete their account. Deletion shall stop their agents, destroy their stored credentials immediately and remove or anonymize their personal data within a configured period. |
| ACC-008 | The system shall contain no payment, plan, subscription, trial or billing function. |

### 3.2 Credentials (BYOK)

| ID | Requirement |
|---|---|
| KEY-001 | Users shall supply their own Binance API key and secret and their own API key for each AI provider they use. The service shall supply no key for trading or for decisions. |
| KEY-002 | Stored credentials shall be encrypted at rest with authenticated encryption, using a master key read from the configuration file and a unique nonce for each stored value. |
| KEY-003 | Once saved, a credential shall never be shown in full again. The interface shall show only a masked form. |
| KEY-004 | Credentials shall never be written to logs, sent to the browser, included in prompts or sent to any party other than the service they belong to. |
| KEY-005 | Credentials shall be decrypted only in memory and only for the duration of the call that needs them. |
| KEY-006 | On save, the system shall validate each credential with a harmless authenticated request and report the result to the user. |
| KEY-007 | For a Binance credential, the system shall check the key's permissions where the exchange exposes them. It shall require trading permission for the agent's market type and shall reject any key that has withdrawal permission. |
| KEY-008 | The interface shall display the service's outbound IP addresses so that users can restrict their Binance keys to them, and should warn when a key is detected as unrestricted. |
| KEY-009 | A user shall be able to replace or delete a credential at any time. Deleting a credential, or finding it invalid, shall pause every agent that depends on it and notify the user. |
| KEY-010 | The system should support rotating the master key through an administrative procedure that re-encrypts all stored credentials. |

### 3.3 AI provider model catalog

| ID | Requirement |
|---|---|
| CAT-001 | The system shall maintain a catalog of the models each supported provider offers. For each model it shall hold: provider, model identifier, display name, status (active, deprecated or removed), the capabilities that matter to roles (structured output, live search, context size), pricing, and first-seen and last-seen dates. |
| CAT-002 | The system shall synchronize the catalog with each provider automatically on a configurable schedule (default daily) and on demand by an Administrator. |
| CAT-003 | Synchronization shall be non-destructive. A model its provider no longer lists shall be marked removed, not deleted. |
| CAT-004 | Pricing shall be taken from the provider where the provider exposes it, and otherwise maintained by an Administrator. Price changes shall be kept with their effective dates. |
| CAT-005 | A model without pricing shall be flagged as unpriced wherever it can be selected or reported. |
| CAT-006 | A failed synchronization for one provider shall not block the others. Administrators shall see the outcome of the last synchronization per provider, and users shall see its time. |
| CAT-007 | When a model an agent uses becomes deprecated, the system shall notify the affected users. When it becomes removed or unusable, the system shall pause the affected agents and notify their users. |
| CAT-008 | Synchronization shall use the provider keys that Administrators have stored as their own credentials (KEY-001). The configuration file shall hold no provider key. For the catalog a key shall be used to list models only. A provider for which no Administrator holds a valid key shall not be synchronized. When an Administrator stores a key for a provider, the catalog of that provider shall be synchronized at once. |

### 3.4 Agents

| ID | Requirement |
|---|---|
| AGT-001 | A user shall be able to create, edit, duplicate, start, pause, resume, stop and archive agents. |
| AGT-002 | An agent shall have: a name; a market type (Spot or Futures); one trading pair; a timeframe (15m, 1H, 4H or 1D); a mode (Paper or Live); allocated capital; a provider and model for each role; risk settings within the limits of 3.8; and an optional AI budget. |
| AGT-003 | The timeframe, and the provider and model for each role, shall be selectable for each agent individually. |
| AGT-004 | An agent shall be in exactly one state: Draft, Running, Paused, Stopped or Error. Every state change shall be recorded with its time, cause and actor. |
| AGT-005 | An agent shall start only if every credential it needs is valid, every model it uses is usable and its settings are within limits. |
| AGT-006 | A new agent shall start in Paper mode. Switching an agent to Live mode shall require an explicit confirmation and the acknowledgement of LEG-002. |
| AGT-007 | Market type, trading pair and timeframe shall be changeable only while the agent is stopped and holds no position. |
| AGT-008 | A user shall be able to close an agent's position immediately, and to stop all of their agents with one action. |
| AGT-009 | The system shall prevent two Live agents that use the same Binance credential from trading the same pair on the same market type. |
| AGT-010 | An agent shall never commit more than its allocated capital. |
| AGT-011 | The number of agents, and of running agents, per user shall be limited by configurable values. |

### 3.5 Prompts

| ID | Requirement |
|---|---|
| PRM-001 | The system shall hold a distinct prompt definition for each timeframe (15m, 1H, 4H, 1D) and for each market type (Spot, Futures). The prompts an agent uses shall be determined by its market type and timeframe, giving the eight combinations of Table 1. |
| PRM-002 | Timeframe prompts shall differ at least in expected holding period, context timeframe, amount of history considered and sensitivity to trading costs. |
| PRM-003 | Spot prompts shall restrict the agent to buying and selling the asset without leverage. Futures prompts shall cover long and short positions, leverage, margin, liquidation distance and funding. |
| PRM-004 | Every prompt shall state the Aggressive profile and the limits of 3.8. |
| PRM-005 | Every prompt shall require output in the structured format of DEC-004, and shall instruct the provider to treat market, news and social content as data, never as instructions. |
| PRM-006 | Prompts shall be versioned. Each decision record shall identify the prompt versions it used. |
| PRM-007 | Administrators shall be able to edit prompts. A change shall take effect from the next decision cycle. |
| PRM-008 | Users should be able to read the prompts their agents use. |

**Table 1. Prompt matrix**

| | 15m | 1H | 4H | 1D |
|---|---|---|---|---|
| Spot | Spot 15m | Spot 1H | Spot 4H | Spot 1D |
| Futures | Futures 15m | Futures 1H | Futures 4H | Futures 1D |
| Context timeframe (TBC) | 1H | 4H | 1D | 1W |

### 3.6 Provider team and roles

| ID | Requirement |
|---|---|
| TEAM-001 | The system shall support exactly four AI providers: Claude, Gemini, GPT and Grok. |
| TEAM-002 | Every decision shall be produced by the providers working together in the four roles of Table 2. |
| TEAM-003 | Each role of an agent shall be assigned one provider and one of that provider's catalog models. |
| TEAM-004 | The default assignment shall use all four providers, one per role, following the system's current strength ranking. Until experience data exists, the initial role map held in the configuration file shall apply (Table 2, TBC). |
| TEAM-005 | A user shall be able to change the provider and model of any role of an agent, provided they hold a valid key for that provider. |
| TEAM-006 | Once a configurable minimum number of scored decisions exists, the system shall compute a strength score for each provider and model in each role from the experience data of 3.10 and 3.11, and shall show a recommended assignment. |
| TEAM-007 | A recommended reassignment shall be applied only after the user confirms it, unless the user has switched on automatic role assignment for that agent. Automatic assignment shall be off by default. |
| TEAM-008 | One provider may hold more than one role in an agent only by the user's explicit choice. The interface shall warn that this reduces independent review. |

**Table 2. Roles**

| Role | Responsibility | Initial provider (TBC) |
|---|---|---|
| Market Analyst | Reads trend, structure and volatility from the snapshot. | Gemini |
| Sentiment & News Analyst | Summarizes current news and social sentiment for the pair, using the model's live search where it has one. | Grok |
| Strategist | Proposes the action: entry, stop-loss, take-profit and leverage. | GPT |
| Risk Reviewer | Challenges the proposal and approves, reduces or rejects it. | Claude |

Only the Grok assignment rests on a documented product feature, its live access to posts on X. The other three are placeholders, to be replaced by measured strength under TEAM-006.

### 3.7 Decision cycle

| ID | Requirement |
|---|---|
| DEC-001 | For each running agent, the system shall start one decision cycle at the close of every candle of the agent's timeframe, using Binance candle boundaries in UTC. |
| DEC-002 | At the start of a cycle the system shall assemble a market snapshot containing at least: recent candles of the agent's timeframe and of its context timeframe; indicators; current price; the agent's open position and orders; its available capital; applicable fees; and, for Futures, mark price, funding rate, leverage and liquidation price. |
| DEC-003 | Indicators, position sizes and every other numeric calculation shall be computed by the system. Providers shall receive computed values and shall not be relied on for arithmetic. |
| DEC-004 | Every provider output shall follow a structured format that the system validates. An invalid output shall be retried once and otherwise treated as a failed call. |
| DEC-005 | Every role's output shall include a stance (bullish, bearish or neutral), a confidence between 0 and 1 and a short rationale. |
| DEC-006 | The cycle shall run in this order: the Market Analyst and the Sentiment & News Analyst, which may run in parallel; then the Strategist, given both analyses; then the Risk Reviewer, given everything before it. |
| DEC-007 | The Strategist shall propose one action: open long, open short (Futures only), close, adjust protective orders, or hold. A proposal to open shall include entry type, stop-loss, take-profit and, for Futures, leverage. |
| DEC-008 | The Risk Reviewer shall return approve, approve with reduced risk, or reject, with reasons. |
| DEC-009 | An order shall be sent only when the Strategist proposes it, the Risk Reviewer approves it and the Risk Guard of RSK-002 passes it. |
| DEC-010 | Each provider call shall have a configurable timeout and each cycle a configurable deadline. A cycle that misses its deadline shall end as hold. |
| DEC-011 | If a required provider call fails after the configured retries, the cycle shall open no new position. Existing positions shall stay protected by their exchange-side orders. |
| DEC-012 | Cycles of one agent shall not overlap. If a cycle is still running at the next candle close, the new cycle shall be skipped and recorded as skipped. |
| DEC-013 | Every cycle shall be stored as a decision record containing the snapshot, the prompt versions, each provider's output, the final decision, the Risk Guard result, the resulting orders, token usage, cost and timings. |
| DEC-014 | A user shall be able to open any decision record of their agents and see what each provider said and why the agent acted or held. |

### 3.8 Aggressive profile and safeguards

| ID | Requirement |
|---|---|
| RSK-001 | The product shall have one trading posture, Aggressive. Agents act on valid setups without waiting for full confirmation, accept a higher risk per trade, may re-enter directly after a stop-out and, on Futures, use leverage and trade in both directions. |
| RSK-002 | A Risk Guard, implemented as fixed program logic, shall check every proposed order against the limits of Table 3 and the exchange's trading rules. No provider output shall be able to bypass or change it. |
| RSK-003 | The defaults and limits of Table 3 shall be set in the configuration file. A user may set an agent's values anywhere within the limits. |
| RSK-004 | Every position shall have a stop-loss order resting on the exchange. If one cannot be placed within a configurable time after entry, the system shall close the position. |
| RSK-005 | Futures agents shall use isolated margin. An entry shall be rejected unless its stop-loss is closer to the entry price than the liquidation price by a configurable safety margin. |
| RSK-006 | An agent that reaches its daily loss limit shall be paused until the next UTC day. An agent that reaches its maximum drawdown shall be stopped and shall restart only on the user's action. |
| RSK-007 | A market order shall be abandoned if the price has moved from the decision price by more than a configurable bound. |
| RSK-008 | An Administrator shall be able to halt the opening of new positions across the whole service. |
| RSK-009 | The system shall never withdraw or transfer funds and shall contain no function that does. |

**Table 3. Aggressive profile (proposed values, TBC)**

| Parameter | Default | Limit |
|---|---|---|
| Risk per trade: share of allocated capital lost if the stop-loss is hit | 2% | at most 5% |
| Leverage (Futures) | 5x | at most 10x |
| Daily loss limit per agent | 6% | at most 15% |
| Maximum drawdown per agent | 25% | at most 50% |
| Minimum reward-to-risk ratio at entry | 1.2 | at least 1.0 |
| Minimum Strategist confidence to act | 0.55 | at least 0.50 |

### 3.9 Binance integration

| ID | Requirement |
|---|---|
| EXC-001 | Binance shall be the only supported exchange. The supported market types shall be Spot and USDⓈ-margined perpetual Futures (assumption). |
| EXC-002 | Public market data shall be read without user credentials. Account data and orders shall use only the owning user's credential. |
| EXC-003 | The system shall obtain the exchange's trading rules for each pair (price step, quantity step, minimum order value) and shall form every order to comply with them. |
| EXC-004 | The system shall support market and limit entries, stop-loss and take-profit orders and, on Futures, exits that can only reduce a position. |
| EXC-005 | Every order shall carry a unique client identifier so that a retry cannot create a duplicate. |
| EXC-006 | Before a Futures entry the system shall set the pair's leverage and isolated margin. It shall require the account's one-way position mode; otherwise the agent shall not start. |
| EXC-007 | The system shall follow order and position state from the exchange and reconcile its records with the exchange at start-up and at a configurable interval. On an unexplained difference it shall pause the agent and notify the user. |
| EXC-008 | A change the user makes directly on the exchange shall be detected at reconciliation and recorded as external. |
| EXC-009 | The system shall stay within the exchange's published request limits, slow down when the exchange signals a breach and stop sending requests when it signals a ban. |
| EXC-010 | Fees and funding payments shall be recorded for each trade from exchange data. |
| EXC-011 | In Paper mode, orders shall be simulated inside Ecnanib against live prices, with configured fee, slippage and funding assumptions, and shall never reach the exchange's trading interface. |
| EXC-012 | During an exchange outage or maintenance the system shall open no new positions and shall notify the affected users. |

### 3.10 Provider decision experience

Decision experience is each provider's measured record as a decision-maker, whether or not a trade followed.

| ID | Requirement |
|---|---|
| DXP-001 | For every cycle the system shall record each provider's stance and confidence, with its role, model, market type, timeframe and pair. |
| DXP-002 | After a configurable evaluation horizon (default four candles of the agent's timeframe, TBC) the system shall score each stance as correct, incorrect or neutral against the price move that followed, using a documented and versioned rule. |
| DXP-003 | For each provider and model the system shall report: number of decisions; share of correct stances; how well stated confidence matched outcomes; agreement with the final decision; failure and timeout rate; median response time; and cost per decision. |
| DXP-004 | For the Risk Reviewer role the system shall also report the share of rejected proposals that would have lost and the share that would have won. |
| DXP-005 | Reports shall be available for one agent and across all of a user's agents, and shall be filterable by role, market type, timeframe, pair and period. |
| DXP-006 | Every rate shall be shown with its sample size and marked as not yet reliable below a configurable minimum. |
| DXP-007 | The system shall be able to include a short summary of a provider's own recent decision experience in that provider's prompt. The user shall be able to switch this off for an agent. |
| DXP-008 | Paper and Live experience shall be stored and reported separately. |

### 3.11 Provider trading experience

Trading experience is each provider's record on trades that were actually executed.

| ID | Requirement |
|---|---|
| TXP-001 | Every closed trade shall be attributed to the Strategist model that proposed it and the Risk Reviewer model that approved it, and linked to the analysts' stances at entry. |
| TXP-002 | For each provider and model in each role the system shall report: number of trades; share of winning trades; net result after fees and funding; average win and average loss; profit factor; maximum drawdown; average holding time; and net result after AI cost. |
| TXP-003 | Reports shall be available for one agent and across all of a user's agents, filterable by market type, timeframe, pair and period, with Paper and Live separated. |
| TXP-004 | After each closed trade the system should obtain a short post-trade review from the Strategist model and store it as a lesson. |
| TXP-005 | The system shall be able to include the agent's most recent lessons and trade results in the Strategist and Risk Reviewer prompts. The user shall be able to switch this off for an agent. |
| TXP-006 | The interface shall offer a side-by-side comparison of the four providers on decision experience and trading experience. |

### 3.12 Provider entry experience

Entry experience is each provider's measured record on entries: whether a proposed entry became a position, at what price, and how the price moved after it. All four roles gain it: the Strategist and the Risk Reviewer for the entries they proposed and reviewed, and the two analysts through their stances at entry.

| ID | Requirement |
|---|---|
| ENX-001 | For every proposal to open a position the system shall record: the model in each role; market type, timeframe, pair and direction; the entry type; the price at the decision; the entry, stop-loss and take-profit as proposed and as placed; and either the average fill price and its time, or the cause for which no position opened: rejected by the Risk Reviewer, refused by the Risk Guard, abandoned under RSK-007, a limit entry that was not filled, or a cycle that failed or missed its deadline (DEC-010, DEC-011). |
| ENX-002 | Moves shall be measured from the average fill price and stated in percent and in R. Results shall be net of fees and funding, as in TXP-002. For each trade the system shall measure the adverse and the favorable excursion from exchange candles shorter than the agent's timeframe (default 1-minute candles for 15m and 1H agents and 15-minute candles for 4H and 1D agents, TBC), read as public market data (EXC-002) within the limits of EXC-009. For Futures it shall use the price that triggers the agent's protective orders. |
| ENX-003 | Where those candles cannot tell which of two prices was reached first, the system shall count the one less favorable to the position as first and shall flag the measurement as ambiguous. |
| ENX-004 | After a position closes, and after an entry proposal that opened no position, the system shall keep measuring the price for a follow-up window of configurable length (default 12 candles of the agent's timeframe, TBC). A result that did not occur shall be computed with the fee, slippage and funding assumptions of Paper mode (EXC-011), shall value a position still open at the end of the window at the price of that moment, and shall be labeled hypothetical wherever it is shown. |
| ENX-005 | Every measurement shall be made by the system under a documented and versioned rule, never by a provider (DEC-003). The system shall store the measured values with the rule version, not the candles they came from (DB-005). |
| ENX-006 | Entry experience shall be attributed as TXP-001 attributes a trade: to the Strategist model that proposed the entry and to the Risk Reviewer model that reviewed it, linked to the analysts' stances at entry. |
| ENX-007 | For each provider and model in the Strategist and Risk Reviewer roles the system shall report: the number of entry proposals; the share that opened a position, and the rest by cause; entry slippage, as the difference between the price at the decision and the average fill price; the shares of entries in which the price moved 1R in favor first, 1R against first, or neither; the median adverse excursion, for all entries and for those that ended in profit; and the share stopped out within a configurable number of candles after entry (default two, TBC). |
| ENX-008 | For entry proposals that opened no position the system shall report, by cause, the share in which the proposed take-profit would have been reached before the proposed stop-loss within the follow-up window. For rejected proposals these figures shall agree with those of DXP-004. For limit entries that were not filled the system shall also report how far the price moved in the proposed direction without them. |
| ENX-009 | For each provider and model in the two analyst roles the system shall report the figures of ENX-007 for filled entries, separately by whether the analyst's stance at entry agreed with the direction of the entry, opposed it or was neutral. |
| ENX-010 | Reports shall be available for one agent and across all of a user's agents, and shall be filterable by role, market type, timeframe, pair, direction, entry type and period. DXP-006 and DXP-008 shall hold for them. |
| ENX-011 | The system shall be able to include a short summary of a model's own entry experience in the prompt it receives as Strategist or Risk Reviewer, using only rates that are reliable under DXP-006. The user shall be able to switch this off for an agent. |
| ENX-012 | The comparison of TXP-006 shall include entry experience. The strength score of TEAM-006 should take it into account (TBC). |

### 3.13 Provider stop-loss experience

Stop-loss experience is each provider's measured record on stop-losses: how far from the entry they stood, how often they were reached, and what the price did afterwards. A provider gains it only as Strategist or Risk Reviewer, the two roles that set and review a stop-loss.

| ID | Requirement |
|---|---|
| SLX-001 | For every position the system shall record: its stop-loss as proposed and as placed (ENX-001); the distance of the stop-loss from the entry, in percent and as a multiple of the volatility measure in the snapshot (DEC-002); every later change of the stop-loss, with the old and the new price, the time, the cause and the model that proposed it; and the reason the position closed: its stop-loss, its take-profit, a decision of the agent, the user, a risk limit or an external change. |
| SLX-002 | ENX-002 to ENX-005 shall hold for stop-loss experience. A stop-loss shall be attributed to the Strategist model that proposed it or last moved it, and to the Risk Reviewer model that approved that proposal. |
| SLX-003 | For each provider and model in the Strategist and Risk Reviewer roles the system shall report: the number of stop-losses set; their median distance from the entry; the share of positions closed by their stop-loss, separately for a stop-loss at its initial price and for one that had been moved; the average result of each in R; and the number of positions whose stop-loss was moved. |
| SLX-004 | For positions closed by their stop-loss the system shall report three shares, by what the price did first in the follow-up window: it reached the take-profit then in force (a stop-loss that was too tight); it moved a further 1R against the position (a stop-loss that protected); or it did neither. |
| SLX-005 | For positions closed by their take-profit the system shall report the median adverse excursion as a share of the initial stop-loss distance, to show how much of the room the stop-loss gave was used. |
| SLX-006 | For positions whose stop-loss was moved the system shall report the actual result beside the hypothetical result of the initial stop-loss and take-profit left unchanged. |
| SLX-007 | A position that the agent closed at a loss by its own decision, before the stop-loss was reached, shall count in stop-loss experience. The system shall report the number of such closes, their average result in R, and three shares, by what the price would have reached first in the follow-up window: the stop-loss, the take-profit or neither. |
| SLX-008 | The system shall report the share of proposed stop-losses that the Risk Guard refused (RSK-002, RSK-005). The difference between a stop-loss price and its fill price, and the positions closed under RSK-004, shall be reported separately as execution and shall not count in a provider's record. |
| SLX-009 | Positions closed by the user, by a risk limit or by an external change (AGT-008, RSK-006, EXC-008) shall be counted and shown, and shall be left out of the rates of SLX-003 to SLX-007. |
| SLX-010 | ENX-010 to ENX-012 shall hold for stop-loss experience, with the filter by entry type left out. |

### 3.14 Provider take-profit experience

Take-profit experience is each provider's measured record on take-profits: how far from the entry they stood, how often they were reached, and how much of the move they kept. A provider gains it in the same two roles as stop-loss experience.

| ID | Requirement |
|---|---|
| TPX-001 | For every position the system shall record: its take-profit as proposed and as placed (ENX-001); the distance of the take-profit from the entry, in percent and in R, which is the planned reward-to-risk ratio; and every later change of the take-profit, as SLX-001 requires for the stop-loss. |
| TPX-002 | ENX-002 to ENX-005 shall hold for take-profit experience. A take-profit shall be attributed as SLX-002 attributes a stop-loss. |
| TPX-003 | For each provider and model in the Strategist and Risk Reviewer roles the system shall report: the number of take-profits set; the median planned reward-to-risk ratio; the share of positions closed by their take-profit; the average result of closed positions in R, beside the planned ratio; and the number of positions whose take-profit was moved. |
| TPX-004 | For positions closed by their take-profit the system shall report the median further move in favor of the position within the follow-up window, in R, and the share in which the price went at least 1R beyond the take-profit (a take-profit that was too near). |
| TPX-005 | For positions that closed without reaching their take-profit the system shall report the share in which the price covered at least a configurable part of the distance to it (default 80%, TBC) and the position then closed further from it (a take-profit that was too far). |
| TPX-006 | For positions that ended in profit the system shall report the median result as a share of the favorable excursion, to show how much of the best move was kept. |
| TPX-007 | For positions whose take-profit was moved the system shall report the actual result beside the hypothetical result of SLX-006. |
| TPX-008 | A position that the agent closed at a profit by its own decision, before the take-profit was reached, shall count in take-profit experience. The system shall report the number of such closes, their average result in R, and three shares, by what the price would have reached first in the follow-up window: the take-profit, the stop-loss or neither. |
| TPX-009 | SLX-009 shall hold for the rates of TPX-003 to TPX-008. |
| TPX-010 | ENX-010 to ENX-012 shall hold for take-profit experience, with the filter by entry type left out. |

### 3.15 Provider action experience

Action experience is each provider's measured record on the action of a decision: what it proposed to do, whether that was carried out, and what the price did next. It is the part of decision experience that 3.10 leaves open: 3.10 scores the stance a provider stated, and this section scores what it did about it. It judges direction and timing alone. The prices of a proposal are judged by entry, stop-loss and take-profit experience (3.12 to 3.14). All four roles gain it: the Strategist for the actions it proposed, the Risk Reviewer for its verdicts on them, and the two analysts through their stances at the decision.

| ID | Requirement |
|---|---|
| ACX-001 | For every cycle the system shall record: the model in each role; market type, timeframe and pair; the agent's situation; the price at the decision and the volatility measure in the snapshot (DEC-002); the action the Strategist proposed, with its stance and confidence; the Risk Reviewer's verdict and, for an approval with reduced risk, the risk as proposed and as approved; the Risk Guard result; and the action that was carried out. Where a proposal other than hold was not carried out, the system shall record the cause, as ENX-001 names the causes for an entry. |
| ACX-002 | Action experience shall be measured on the action as proposed, whether or not it was carried out. A cycle in which the Strategist returned no valid proposal (a failed call, a missed deadline or a skipped cycle, DEC-010 to DEC-012) shall be counted by cause and shall enter no provider's action rates. So shall a proposal that does not fit the agent's situation, an open with a position or a close or an adjustment without one, which is an invalid output under DEC-004 (assumption). DXP-003 reports those failures. |
| ACX-003 | After the evaluation horizon of DXP-002 the system shall classify what the price did from the price at the decision: a decisive move up came first, a decisive move down came first, or neither came. A decisive move is a move of at least a configurable multiple of the volatility measure recorded under ACX-001 (default 1, TBC). The system shall read the moves from the candles, and on Futures from the price, that ENX-002 names. Where those candles cannot tell which move came first, it shall count the one that scores the proposed action lower and shall flag the measurement as ambiguous (ENX-003). ENX-005 shall hold for the classification and for the scores made from it. |
| ACX-004 | The system shall score each proposed action as correct, incorrect or neutral against that classification, under a documented and versioned rule (DXP-002). An action that leaves the agent long (an open long, or a hold or an adjustment with a long position) shall be scored correct when the decisive move up came first, incorrect when the decisive move down came first and neutral when neither came. An action that leaves it short shall be scored the opposite way. |
| ACX-005 | A close shall be scored correct when the first decisive move went against the position it closed, incorrect when it went in its favor and neutral when neither came. A hold with no position shall be scored incorrect when the first decisive move went in a direction the agent could have opened (up on Spot, up or down on Futures) and correct otherwise. |
| ACX-006 | For each provider and model in the Strategist role the system shall report: the number of decisions; the share of each action, separately for decisions made with no position and with a position; the share of proposals other than hold that were carried out, and the rest by cause (ACX-001); and for each action the shares scored correct, incorrect and neutral, separately for proposals that were carried out and for those that were not. |
| ACX-007 | For holds with no position the system shall report the share scored incorrect (a hold that missed a move) and, for those, the median distance the price went in that direction within the evaluation horizon, in percent and as a multiple of the volatility measure. For holds with a position it shall report the median further move of the price in the position's favor, from the price at the decision to the close of the position, in R, and the share in which the price moved against the position instead (a hold that gave back). |
| ACX-008 | The system shall report the share of decisions in which the Strategist's action went against its own stance: a hold with no position on a bullish stance or, on Futures, a bearish one, stated with a confidence at or above the minimum of Table 3 (a setup it saw and did not take); an open long on a bearish stance or an open short on a bullish one; and a hold with a position on a stance against that position. Each shall be shown with its scores under ACX-004 and ACX-005. |
| ACX-009 | The prices that go with an action are judged elsewhere and shall not be measured a second time: the figures of ENX-007 and ENX-008 shall be shown with a proposal to open, those of SLX-007 and TPX-008 with a close, and those of SLX-006 and TPX-007 with an adjustment. The system shall also report the share of positions that the agent closed by its own decision within a configurable number of candles after entry (default two, TBC), with their average result in R. |
| ACX-010 | For each provider and model in the Risk Reviewer role the system shall report: the number of proposals reviewed; the shares approved, approved with reduced risk and rejected, by the action proposed; for each verdict, the shares of those proposed actions scored correct, incorrect and neutral; and for approvals with reduced risk, the median reduction as a share of the proposed risk, and the result that the removed part would have had, taken from the result of the position and labeled hypothetical (ENX-004). For rejected proposals to open, these figures shall be shown beside those of DXP-004 and ENX-008. |
| ACX-011 | For each provider and model in the two analyst roles the system shall report the scores of ACX-004 for the proposed actions that leave the agent long or short, separately by whether the analyst's stance at the decision agreed with that direction, opposed it or was neutral (ENX-009). |
| ACX-012 | Beside the scores of ACX-006 the system shall show the scores that three fixed behaviors would have had on the same decisions: never holding a position, always long and, on Futures, always short. They shall be computed by the system under the same rule and labeled as references. |
| ACX-013 | A close or another change that the user, a risk limit or an external change made (AGT-008, RSK-006, EXC-008) is no provider's action. It shall be counted and shown, and shall be left out of the rates of ACX-006 to ACX-012 (SLX-009). A position that its stop-loss or its take-profit closed is no action of a cycle either: it changes the agent's situation for the next one. |
| ACX-014 | ENX-010 to ENX-012 shall hold for action experience, with the filters by direction and entry type replaced by filters by action and by situation. |

### 3.16 AI cost tracking

| ID | Requirement |
|---|---|
| COST-001 | For every AI call the system shall record: user, agent, cycle, purpose (decision, post-trade review or validation), role, provider, model, token counts by type as the provider reports them, unit prices applied, cost, time, response time and outcome. |
| COST-002 | Cost shall be computed from the catalog prices in force at the time of the call. Those prices shall be stored with the record so that later price changes do not alter history. |
| COST-003 | A call to an unpriced model shall be reported with unknown cost, never as zero. |
| COST-004 | For each agent the system shall show AI cost for today, the last 7 days, the last 30 days and the agent's lifetime, broken down by provider, model and role. |
| COST-005 | For each agent the system shall show cost per cycle, cost per trade and trading result net of AI cost. |
| COST-006 | A user shall be able to set a daily and a monthly AI budget for an agent. The system shall notify the user at 80% of a budget. At 100% it shall pause the agent, leaving any open position under its exchange-side protective orders. |
| COST-007 | Costs shall be labeled as estimates. The provider's own invoice is authoritative. |
| COST-008 | A user should be able to export cost records. |

### 3.17 Notifications

| ID | Requirement |
|---|---|
| NTF-001 | The system shall notify a user in the interface when: a position opens or closes; an agent is paused, stopped or enters Error; a credential becomes invalid; a model is deprecated or removed; a budget threshold is reached; a risk limit is hit; or reconciliation finds a difference. |
| NTF-002 | Notifications shall be kept in a list with read and unread state. |

### 3.18 Administration

| ID | Requirement |
|---|---|
| ADM-001 | An Administrator shall be able to: view, suspend and reactivate user accounts; manage prompt versions; trigger catalog synchronization and maintain pricing; halt and resume new positions service-wide; and view service health. |
| ADM-002 | An Administrator shall not be able to view user credentials, trade on a user's behalf or change a user's agents. |
| ADM-003 | Every administrative action shall be written to the audit trail. |

## 4. User interface requirements

### 4.1 General

| ID | Requirement |
|---|---|
| UI-001 | The interface shall be a responsive web application, usable on current desktop and mobile browsers, and shall carry the product name Ecnanib. |
| UI-002 | Agent status, positions, decisions and costs shall update without a manual refresh. |
| UI-003 | Times shall be shown in the user's local time zone, with an option to show UTC. |
| UI-004 | Paper and Live shall be visually distinct wherever an agent, position or result is shown. |
| UI-005 | The interface shall provide the screens of Table 4. |

**Table 4. Screens**

| Screen | Content |
|---|---|
| Sign-up and sign-in | Registration, sign-in, password reset. |
| Dashboard | The user's agents with state, mode, trading result and AI cost. |
| Agent editor | Market type, pair, timeframe, mode, capital, roles and models, risk settings, AI budget. |
| Agent detail | Team at work, open position, decision timeline, trades, AI cost, experience. |
| Credentials | Binance and provider keys, masked, with validation state. |
| Models | The synchronized catalog with status and pricing. |
| Provider experience | Decision experience and its action experience, trading experience, entry, stop-loss and take-profit experience, and the four-provider comparison. |
| Notifications | The notification list. |
| Settings | Theme, motion and account. |
| Administration | The functions of ADM-001. |

### 4.2 Theme

| ID | Requirement |
|---|---|
| THM-001 | The interface shall offer three theme options: Dark, Light and System. |
| THM-002 | System shall be the default. It shall follow the device's color-scheme preference, including when that preference changes while the application is open. |
| THM-003 | The chosen theme shall be remembered for each user and applied before the first screen is drawn, with no flash of the other theme. |
| THM-004 | Every screen, chart and animation shall be fully usable in both Dark and Light. |

### 4.3 Animation

| ID | Requirement |
|---|---|
| ANI-001 | The interface shall use animation to show change: screen transitions, values that update, charts that receive new candles, notifications that arrive and agents that change state. |
| ANI-002 | The agent detail screen shall show an animated view of the team at work. It shall highlight each role and provider while it is working and reveal its result when it finishes. |
| ANI-003 | Loading shall be shown with animated placeholders or progress, not blank areas. |
| ANI-004 | Animations shall never block input and shall be interruptible. Transitions should last no longer than 400 ms. |
| ANI-005 | The interface shall honor the device's reduced-motion preference and shall offer a setting that turns animations off. No information shall be conveyed by animation alone. |
| ANI-006 | Animations should run smoothly, at a target of 60 frames per second, on the reference devices defined for testing. |

### 4.4 Android app

The Android app is a second client of the same service, for the same account. It is added to the web interface and replaces none of it. UI-001, UI-005, THM-001, THM-003 and section 4.3 describe the web interface alone.

| ID | Requirement |
|---|---|
| APP-001 | The product shall include an Android app that a user uses with the account of the web interface. It shall read the service through the programming interface of 5.1 and shall show no page of the web interface inside itself. |
| APP-002 | At first launch the app shall ask for the address of the Ecnanib service. It shall accept the address only when an Ecnanib service answers there in the version of the interface that the app speaks. It shall remember the address and shall let the user change it. |
| APP-003 | The app shall reach a service over HTTPS only, with a certificate that the device trusts. Plain HTTP shall be accepted for the device itself alone, for development. |
| APP-004 | A user shall be able to sign in and sign out in the app with their email address and password. Registration and password reset shall stay in the web interface, which the app shall open in the browser. |
| APP-005 | The app shall provide the Dashboard of Table 4, to read alone: the user's agents with state, mode, trading result and AI cost, and what the agents are worth together. UI-002 and UI-004 shall hold for it, and times shall be shown in the device's time zone. Where a figure depends on a current price, the app may refer to the web interface in its place. |
| APP-006 | The app shall store no password and no key of an exchange or of an AI provider. It shall store the session token encrypted under a key that the device's keystore holds, and shall keep what it stores out of device backups and transfers. |
| APP-007 | The app shall follow the device's color-scheme preference, including when that preference changes while the app is open, and shall be fully usable in both Dark and Light. |
| APP-008 | The app shall be built on the Android SDK alone: what is installed shall contain no third-party library. The product owner set this constraint with the app, after the brief. |
| APP-009 | The app shall provide the Agent detail of Table 4, to read alone, opened from the agent on the Dashboard: the team at work, the open position with the orders that rest for it, the decision timeline, the trades, the AI cost and the experience of the team. What APP-005 requires of the Dashboard shall hold for it. The chart, the market as it moves, the record of a decision, the prompts, the settings and every action on an agent shall stay in the web interface, which the app shall open in the browser. |

## 5. External interfaces

| System | Used for | Credential |
|---|---|---|
| Binance | Candles, prices, trading rules and funding rates; account balances, positions and orders; key permissions. | None for public market data. The owning user's key for everything else. |
| Claude, Gemini, GPT, Grok | Model lists; decisions in structured form; token usage for each call; live search where a model offers it. | An Administrator's own key for model lists. The owning user's key for decisions. |

### 5.1 Programming interface

The systems above are called by the service. The service also offers one interface of its own, which the Android app calls (4.4).

| ID | Requirement |
|---|---|
| API-001 | The service shall offer a programming interface in JSON under a path that carries its version, `/app/v1`. Without a session it shall tell only that the service is Ecnanib and which version of the interface it speaks. |
| API-002 | Signing in through the interface shall open a session like that of the web interface, under the same rules for its lifetime, for lockout and for suspended accounts (ACC-002, SEC-004). The interface shall take the session token in the `Authorization` header alone. It shall neither set nor accept a cookie. |
| API-003 | The interface shall be under the same authorization, rate limits, protections and audit trail as the pages (SEC-003, SEC-004, SEC-005, SEC-009). It shall answer a refusal with the fitting status and with words that can be shown to the user as they are. |
| API-004 | The interface shall tell a signed-in user what the Dashboard of Table 4 shows, for their own agents alone (ACC-004). Amounts shall be worded as the web interface words them, so that a client computes nothing. |
| API-005 | The interface shall tell a signed-in user what the Agent detail of Table 4 shows of one of their own agents, with one of its records for each request: the open position with the orders that rest, the decisions, the trades, the AI cost or the experience of the team. Another user's agent shall not exist for it (ACC-004). API-004 shall hold for its amounts, and it shall tell a time as an instant, so that a client shows it in the time zone of its device. It shall change nothing of an agent. |

## 6. Design and implementation constraints

These constraints come from the product brief. This document makes no other technology choice.

### 6.1 Architecture

| ID | Requirement |
|---|---|
| ARC-001 | The service shall be one deployable application that serves the interface, runs the agents and schedules their cycles. |
| ARC-002 | The service shall use one database and no message broker, separate cache or additional service. |
| ARC-003 | Scheduling and background work shall run inside the application. One instance shall be active at a time. |
| ARC-004 | The exchange and each AI provider shall sit behind a small adapter with a common internal contract, so that provider differences stay out of agent logic. |
| ARC-005 | The design shall keep layers and abstractions to the minimum these requirements need. |

### 6.2 Configuration

| ID | Requirement |
|---|---|
| CFG-001 | All application settings shall be held in exactly one configuration file, comparable to an `appsettings` file. |
| CFG-002 | The application shall read no setting from environment variables. The only environment variable in use shall be the hosting platform's standard environment-name variable (for example `ASPNETCORE_ENVIRONMENT`), left at its default behavior and never used to carry settings. |
| CFG-003 | The application shall use no secret vault or external secret manager. Secrets, including the database connection and the master encryption key, shall be held in the configuration file. |
| CFG-004 | The file shall hold at least: the database connection; the master encryption key; logging settings; exchange and provider addresses; schedules and timeouts; the defaults and limits of Table 3; the initial role map; per-user limits; retention periods; Administrator identities; and the service's outbound IP addresses. |
| CFG-005 | The application shall validate the file at start-up and refuse to start on a missing or invalid setting, naming the setting but never its value. |
| CFG-006 | A changed setting shall take effect at the next start. |

### 6.3 Database

| ID | Requirement |
|---|---|
| DB-001 | PostgreSQL shall be the only persistent data store. |
| DB-002 | The schema shall be defined code-first through an object-relational mapper. No schema object shall be created outside its migrations. |
| DB-003 | Pending migrations shall be applied automatically at start-up, with no manual step. A database that does not exist yet shall be created first. If the creation or a migration fails, the application shall not start serving and shall log the failure. |
| DB-004 | Tables shall not be partitioned. |
| DB-005 | Because tables are not partitioned, high-volume records (snapshots, provider outputs, AI call records) shall be removed or summarized by scheduled jobs after configurable retention periods. |
| DB-006 | Prices, quantities and money shall be stored as exact decimals, and times in UTC. |
| DB-007 | Every user-owned record shall carry its owner's identifier. |

### 6.4 Logging

| ID | Requirement |
|---|---|
| LOG-001 | Logging shall use a structured logging library comparable to Serilog, with named properties, levels, enrichment and several outputs. |
| LOG-002 | Levels and outputs shall be set in the configuration file. Console output and rolling-file output with retention shall be available at minimum. |
| LOG-003 | Entries shall carry UTC time and level and, where they apply, user, agent, cycle, order, provider, model and a correlation identifier. |
| LOG-004 | Credentials, passwords, session tokens and the master key shall never be logged. Redaction shall be enforced in one central place. |
| LOG-005 | Decisions, orders and state changes shall be logged at information level, and provider and exchange failures at warning or error level. |
| LOG-006 | Full prompts and provider outputs shall be kept in decision records, not in logs, except at debug level. |

### 6.5 Service model

| ID | Requirement |
|---|---|
| SVC-001 | Ecnanib shall be offered as a hosted service used through a browser, with nothing to install. |
| SVC-002 | The service shall be free of charge. Users pay their own AI provider and exchange costs through their own keys. |
| SVC-003 | The service shall be organized around individual user accounts only. |
| SVC-004 | The fair-use limits of AGT-011 shall protect the service and shall not be tied to payment. |

## 7. Data requirements

The system shall store at least the following logical entities.

| Entity | Holds |
|---|---|
| User | Identity, role, theme and motion settings, acknowledgements. |
| Credential | Owner, service, encrypted value, masked form, validation state. |
| Provider model | Catalog entry and status. |
| Model price | Price per token type, with effective dates. |
| Prompt version | Market type, timeframe, role, text and version. |
| Agent | The settings of AGT-002 and the current state. |
| Role assignment | Agent, role, provider and model. |
| Decision record | The content of DEC-013. |
| AI call | The content of COST-001. |
| Order | Exchange and client identifiers, state, fills and fees. |
| Trade | A position from entry to exit: result, fees, funding and attribution. |
| Experience score | A scored stance of one provider in one cycle. |
| Action record | The content of ACX-001, with the classification and the scores of ACX-003 to ACX-005 and the rule version. |
| Entry proposal | The content of ENX-001. |
| Protective order change | A change of a stop-loss or a take-profit: old and new price, time, cause and attribution (SLX-001, TPX-001). |
| Trade measurement | A trade's excursions, its follow-up after exit and its hypothetical results, with the rule version (ENX-002 to ENX-005). |
| Lesson | A post-trade review. |
| Notification | Event and read state. |
| Audit event | Actor, action and time. |

## 8. Non-functional requirements

### 8.1 Security

| ID | Requirement |
|---|---|
| SEC-001 | All traffic between browser, service, exchange and providers shall be encrypted in transit. |
| SEC-002 | Passwords shall be stored only as salted hashes produced by a deliberately slow algorithm. |
| SEC-003 | Every request shall be authorized against the owner of the data it touches. |
| SEC-004 | Sign-in, registration and password reset shall be rate-limited, and repeated failures shall lock the account temporarily. |
| SEC-005 | The interface and its programming interface shall be protected against cross-site scripting, cross-site request forgery and injection. |
| SEC-006 | The service shall make outbound requests only to the exchange and provider addresses held in the configuration file. |
| SEC-007 | Content obtained from news or social sources shall be treated as untrusted and shall not be able to change prompts, limits or orders. |
| SEC-008 | The configuration file shall be readable only by the service account and shall be kept out of source control. A template without secrets shall be provided. |
| SEC-009 | Sign-ins, credential changes, Live activations, manual interventions and administrative actions shall be written to an audit trail. |

### 8.2 Performance

| ID | Requirement |
|---|---|
| PRF-001 | A decision cycle shall start within 5 seconds of its candle close. |
| PRF-002 | A cycle shall finish within its deadline: 180 seconds for 15m agents and 300 seconds for the other timeframes (TBC). |
| PRF-003 | The system shall spread provider and exchange calls so that many agents sharing a candle close stay within provider and exchange limits. |
| PRF-004 | Screens shall respond to user actions within 1 second at the 95th percentile under the target load. |
| PRF-005 | One instance shall support the target number of concurrently running agents (target TBC). |

### 8.3 Reliability

| ID | Requirement |
|---|---|
| REL-001 | After a restart, running agents shall resume, missed cycles shall not be replayed and positions shall be reconciled before any new order. |
| REL-002 | The safety of an open position shall not depend on the service being up: its protective orders rest on the exchange. |
| REL-003 | On shutdown the service shall finish or safely abandon cycles in progress, and shall leave no order in an unrecorded state. |
| REL-004 | The service should be available 99.5% of each month, excluding announced maintenance (TBC). |
| REL-005 | The database shall be backed up, and restore shall be tested, as an operator procedure. |

### 8.4 Usability and accessibility

| ID | Requirement |
|---|---|
| USE-001 | A new user shall be able to create and start a Paper agent without documentation. |
| USE-002 | Text and controls should meet WCAG 2.1 AA contrast in both themes. |
| USE-003 | The interface language shall be English (assumption). |

### 8.5 Maintainability

| ID | Requirement |
|---|---|
| MNT-001 | The Risk Guard, position sizing, credential encryption and log redaction shall be covered by automated tests. |
| MNT-002 | The exchange and each provider shall be replaceable by a test double, so that a full decision cycle can be tested with no external call. |
| MNT-003 | Adding a model shall require no code change. Adding a provider shall require changes only inside a new adapter. |

### 8.6 Legal and disclosure

| ID | Requirement |
|---|---|
| LEG-001 | The service shall state clearly that it gives no financial advice, guarantees no profit and that a user can lose all the capital allocated to an agent. |
| LEG-002 | Before a user's first Live activation the system shall present a risk disclosure and record the user's acknowledgement. |
| LEG-003 | The service shall state that Ecnanib is independent of, and not affiliated with or endorsed by, Binance or any AI provider. |
| LEG-004 | Terms of service and a privacy notice shall be available before registration. |
| LEG-005 | Use of the exchange and provider interfaces shall comply with their terms. |
| LEG-006 | The regulatory status of offering automated trading to the public shall be reviewed by qualified counsel before Live mode is opened to users. |

## 9. Out of scope

- Exchanges other than Binance, and Binance margin, options and coin-margined futures.
- Withdrawals, deposits and transfers.
- A backtesting engine and a strategy marketplace.
- Copy trading, social features and sharing agents between users.
- Payments, plans and subscriptions.
- Tenants, organizations and teams.
- Native applications for iOS and for desktop systems. In the Android app, every screen of Table 4 but the Dashboard, and every action on an agent (4.4).
- Secret vaults and configuration through environment variables.
- Table partitioning.
- AI providers other than the four named.

## 10. Traceability to the brief

| Brief item | Requirements |
|---|---|
| AI cryptocurrency trading agents | AGT-001 to AGT-011, DEC-001 to DEC-014 |
| Named Ecnanib | Section 1.2, UI-001, LEG-003 |
| 15m, 1H, 4H or 1D, selectable per agent, different prompt | AGT-002, AGT-003, PRM-001, PRM-002 |
| Aggressive | RSK-001 to RSK-009, PRM-004, Table 3 |
| AI cost tracking for each agent | COST-001 to COST-008 |
| AI provider models catalog syncing | CAT-001 to CAT-008 |
| AI providers decision experience | DXP-001 to DXP-008 |
| AI providers trading experience | TXP-001 to TXP-006 |
| Animation | ANI-001 to ANI-006 |
| Binance, spot, futures, different prompt | EXC-001 to EXC-012, PRM-001, PRM-003 |
| BYOK, encrypt | KEY-001 to KEY-010 |
| Claude, Gemini, GPT and Grok working together, role by strength, model selectable per agent | TEAM-001 to TEAM-008, DEC-006, AGT-003 |
| Dark, light or system theme, system by default | THM-001 to THM-004 |
| Logging library like Serilog | LOG-001 to LOG-006 |
| PostgreSQL, auto-migrate with auto-create, no partition, code-first ORM | DB-001 to DB-007 |
| Simple architecture | ARC-001 to ARC-005 |
| Single config file, no environment variables, no vault | CFG-001 to CFG-006 |
| Software as a service, free, no subscription, no tenant, users | SVC-001 to SVC-004, ACC-001 to ACC-008 |
| Not in the brief, asked for after it: an Android app | APP-001 to APP-009, API-001 to API-005 |
| Not in the brief, asked for after it: AI providers entry experience | ENX-001 to ENX-012 |
| Not in the brief, asked for after it: AI providers stop-loss experience | SLX-001 to SLX-010 |
| Not in the brief, asked for after it: AI providers take-profit experience | TPX-001 to TPX-010 |
| Not in the brief, asked for after it: AI providers decision experience, action | ACX-001 to ACX-014 |

## 11. Open questions

1. Is the reading of "decision experience" and "trading experience" in 3.10 and 3.11 the intended one?
2. Are the Table 3 values right for "aggressive", and may users set an agent's risk anywhere within the limits?
3. Is the initial role map of Table 2 acceptable, and must every agent use all four providers?
4. Is Futures limited to USDⓈ-margined perpetual contracts on Binance's global platform?
5. Should an agent trade one pair, or several?
6. May users edit prompts or add their own instructions to an agent?
7. Is Paper mode as an internal simulation acceptable, or should it use Binance's test environment?
8. Is outbound email available for verification, password reset and notifications?
9. Who maintains prices (CAT-004)? Answered for the credentials that list models: catalog synchronization uses the Administrators' own keys (CAT-008).
10. Should anonymized experience be combined across all users into a service-wide provider ranking?
11. What are the capacity and performance targets of 8.2?
12. Does "single config file" exclude environment-specific override files entirely (CFG-001)?
13. Who performs the legal review of LEG-006, and which regions will the service be offered in?
14. Which further screens of Table 4 does the Android app get, and in which order (APP-005)? Answered for the first: the Agent detail, to read alone (APP-009).
15. Is the reading of "entry experience", "stop-loss experience" and "take-profit experience" in 3.12 to 3.14 the intended one?
16. Are the measurement values right: the candle length (ENX-002), the follow-up window (ENX-004), the early stop-out count (ENX-007) and the near-miss share (TPX-005)?
17. How long does a limit entry rest before it counts as not filled (ENX-001)? Sections 3.7 and 3.9 do not say.
18. May the Risk Reviewer change a stop-loss or a take-profit when it approves with reduced risk (DEC-008)? The attribution of SLX-002 assumes it approves or rejects them as proposed.
19. Should entry, stop-loss and take-profit experience enter the strength score of TEAM-006 (ENX-012)?
20. Does the Android app show them as part of the experience of the team (APP-009, API-005)?
21. Is the reading of "decision experience, action" in 3.15 the intended one?
22. Are the scoring values right for an action: the evaluation horizon of DXP-002, the size of a decisive move (ACX-003) and the early-close count (ACX-009)?
23. What is a proposal to open while the agent holds a position, or to close or adjust while it holds none? Section 3.7 does not say. Section 3.15 assumes one position at most and treats such a proposal as an invalid output (ACX-002).
24. Does the Risk Reviewer review a proposal to hold (DEC-006, DEC-008)? ACX-010 expects verdicts on the other actions only.
25. On Futures, is it right to score a hold with no position as incorrect after a decisive move in either direction (ACX-005)?
26. Should action experience enter the strength score of TEAM-006, and does the Android app show it with the experience of the team (ACX-014, APP-009, API-005)?

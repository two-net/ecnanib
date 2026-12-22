//! The structured format of a role's answer (DEC-004), as a prompt requires
//! it (PRM-005).
//!
//! [`fields`] is the one place that says what an answer holds: the stance,
//! the confidence and the rationale of every role (DEC-005), the proposal of
//! the Strategist (DEC-007) and the verdict of the Risk Reviewer (DEC-008).
//! The Output section of every prompt is written from it, and issue #12
//! validates what a provider answers against it: a field is in an answer
//! exactly when its [`When`] holds, and is of its [`Kind`].
//!
//! The words of a stance and of an action are those of the data model, so a
//! prompt asks for what a decision record stores.

use std::fmt::Write as _;

use sea_orm::{ActiveEnum, Iterable};

use crate::{
    db::entity::{decision::Action, experience_score::Stance},
    exchange::MarketType,
    provider::Role,
};

/// The names of the fields, as an answer writes them.
pub mod name {
    pub const STANCE: &str = "stance";
    pub const CONFIDENCE: &str = "confidence";
    pub const RATIONALE: &str = "rationale";
    pub const ACTION: &str = "action";
    pub const ENTRY_TYPE: &str = "entry_type";
    pub const ENTRY_PRICE: &str = "entry_price";
    pub const STOP_LOSS: &str = "stop_loss";
    pub const TAKE_PROFIT: &str = "take_profit";
    pub const LEVERAGE: &str = "leverage";
    pub const VERDICT: &str = "verdict";
    pub const REASONS: &str = "reasons";
    pub const RISK_PER_TRADE_PERCENT: &str = "risk_per_trade_percent";
}

/// How a proposal to open enters the market (DEC-007).
pub const ENTRY_TYPES: [&str; 2] = ["market", "limit"];

/// What the Risk Reviewer returns (DEC-008).
pub const VERDICTS: [&str; 3] = [APPROVE, APPROVE_REDUCED, REJECT];
pub const APPROVE: &str = "approve";
pub const APPROVE_REDUCED: &str = "approve_reduced";
pub const REJECT: &str = "reject";

/// The longest rationale, in characters: DEC-005 asks for a short one.
pub const LONGEST_RATIONALE: usize = 600;

/// How many reasons the Risk Reviewer gives at most, and the longest of
/// them, in characters.
pub const MOST_REASONS: usize = 5;
pub const LONGEST_REASON: usize = 200;

/// One field of an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    /// One of [`name`].
    pub name: &'static str,
    pub kind: Kind,
    pub when: When,
    /// What the field says, for the provider.
    pub meaning: &'static str,
}

/// What a field holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// One of these words.
    OneOf(Vec<String>),
    /// A number from 0 to 1.
    Share,
    /// A price of the pair: a plain decimal number, written as a string so
    /// that it stays exact (DB-006).
    Price,
    /// A whole number of 1 or more.
    Whole,
    /// A percentage above 0, as a number: 1.5 is 1.5%.
    Percent,
    /// A text of at most so many characters.
    Text(usize),
    /// At least one text and at most `most`, each of at most `longest`
    /// characters.
    Texts { most: usize, longest: usize },
}

/// When an answer holds a field. It holds it then, and never otherwise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum When {
    Always,
    /// When the field named first holds one of these words.
    With(&'static str, Vec<String>),
}

/// The fields of the answer of `role` for an agent on `market`, in the order
/// a prompt lists them.
pub fn fields(role: Role, market: MarketType) -> Vec<Field> {
    let mut fields = vec![
        Field {
            name: name::STANCE,
            kind: Kind::OneOf(Stance::iter().map(|stance| stance.to_value()).collect()),
            when: When::Always,
            meaning: "Where you expect the price of the pair to go over the holding period: up, \
                      down or neither.",
        },
        Field {
            name: name::CONFIDENCE,
            kind: Kind::Share,
            when: When::Always,
            meaning: match role {
                Role::Strategist => {
                    "How sure you are of your proposal. Below the agent's minimum confidence no \
                     position is opened."
                }
                _ => "How sure you are of your stance: 0 is not at all, 1 is certain.",
            },
        },
        Field {
            name: name::RATIONALE,
            kind: Kind::Text(LONGEST_RATIONALE),
            when: When::Always,
            meaning: "Why, in a few sentences: what you saw and how you weighed it.",
        },
    ];
    match role {
        Role::MarketAnalyst | Role::SentimentNewsAnalyst => {}
        Role::Strategist => fields.extend(proposal(market)),
        Role::RiskReviewer => fields.extend(review()),
    }
    fields
}

/// The actions that the Strategist of an agent on `market` proposes
/// (DEC-007). A short position exists on Futures only (PRM-003).
pub fn actions(market: MarketType) -> Vec<Action> {
    Action::iter()
        .filter(|action| market == MarketType::Futures || *action != Action::OpenShort)
        .collect()
}

/// What the Strategist adds: one action, and what belongs to it (DEC-007).
fn proposal(market: MarketType) -> Vec<Field> {
    let words = |actions: &[Action]| -> Vec<String> {
        let allowed = self::actions(market);
        let kept = actions.iter().filter(|action| allowed.contains(action));
        kept.map(|action| action.to_value()).collect()
    };
    let opens = words(&[Action::OpenLong, Action::OpenShort]);
    let places = words(&[Action::OpenLong, Action::OpenShort, Action::Adjust]);
    let mut fields = vec![
        Field {
            name: name::ACTION,
            kind: Kind::OneOf(words(&Action::iter().collect::<Vec<_>>())),
            when: When::Always,
            meaning: match market {
                MarketType::Spot => {
                    "The one action you propose: buy the asset (open_long), sell what the agent \
                     holds (close), move the protective orders of its position (adjust), or do \
                     nothing (hold)."
                }
                MarketType::Futures => {
                    "The one action you propose: open a long or a short position, close the \
                     position the agent holds, move its protective orders (adjust), or do nothing \
                     (hold)."
                }
            },
        },
        Field {
            name: name::ENTRY_TYPE,
            kind: Kind::OneOf(ENTRY_TYPES.map(str::to_owned).to_vec()),
            when: When::With(name::ACTION, opens.clone()),
            meaning: "How the position is entered: at the market price now, or with a limit order \
                      at a price of your choosing.",
        },
        Field {
            name: name::ENTRY_PRICE,
            kind: Kind::Price,
            when: When::With(name::ENTRY_TYPE, vec!["limit".to_owned()]),
            meaning: "The price of the limit order.",
        },
        Field {
            name: name::STOP_LOSS,
            kind: Kind::Price,
            when: When::With(name::ACTION, places.clone()),
            meaning: "The price at which the position is closed at a loss. With adjust, the \
                      stop-loss as it is to be from now.",
        },
        Field {
            name: name::TAKE_PROFIT,
            kind: Kind::Price,
            when: When::With(name::ACTION, places),
            meaning: "The price at which the position is closed at a gain. With adjust, the \
                      take-profit as it is to be from now.",
        },
    ];
    if market == MarketType::Futures {
        fields.push(Field {
            name: name::LEVERAGE,
            kind: Kind::Whole,
            when: When::With(name::ACTION, opens),
            meaning: "The leverage of the position, at most the agent's leverage.",
        });
    }
    fields
}

/// What the Risk Reviewer adds: a verdict with its reasons (DEC-008).
fn review() -> Vec<Field> {
    vec![
        Field {
            name: name::VERDICT,
            kind: Kind::OneOf(VERDICTS.map(str::to_owned).to_vec()),
            when: When::Always,
            meaning: "Whether the proposal goes ahead as it is, goes ahead with less risk, or \
                      does not go ahead.",
        },
        Field {
            name: name::REASONS,
            kind: Kind::Texts {
                most: MOST_REASONS,
                longest: LONGEST_REASON,
            },
            when: When::Always,
            meaning: "Why, the strongest reason first.",
        },
        Field {
            name: name::RISK_PER_TRADE_PERCENT,
            kind: Kind::Percent,
            when: When::With(name::VERDICT, vec![APPROVE_REDUCED.to_owned()]),
            meaning: "The risk per trade to take in place of the agent's: above 0 and below the \
                      agent's risk per trade.",
        },
    ]
}

/// Each word as an answer writes it: in quotation marks.
fn quoted(words: &[String]) -> Vec<String> {
    words.iter().map(|word| format!("\"{word}\"")).collect()
}

/// "a", "a or b", "a, b or c", each in quotation marks.
fn any_of(words: &[String]) -> String {
    match quoted(words).as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} or {last}", first.join(", ")),
    }
}

impl Kind {
    /// What the field holds, as a prompt says it.
    fn said(&self) -> String {
        match self {
            Self::OneOf(words) => format!("one of {}", quoted(words).join(", ")),
            Self::Share => "a number from 0 to 1".to_owned(),
            Self::Price => {
                "a price of the pair, as a string of digits with a decimal point where it has a \
                 fraction, such as \"67123.5\""
                    .to_owned()
            }
            Self::Whole => "a whole number of 1 or more".to_owned(),
            Self::Percent => "a percentage above 0, as a number: 1.5 is 1.5%".to_owned(),
            Self::Text(longest) => format!("a text of at most {longest} characters"),
            Self::Texts { most, longest } => {
                format!("a list of 1 to {most} texts, each of at most {longest} characters")
            }
        }
    }
}

impl When {
    /// When the answer holds the field, as a prompt says it.
    fn said(&self) -> String {
        match self {
            Self::Always => "Always.".to_owned(),
            Self::With(field, words) => format!("Only when `{field}` is {}.", any_of(words)),
        }
    }
}

/// The Output section of the prompt of `role` for an agent on `market`
/// (PRM-005): the format that the answer must have.
pub fn section(role: Role, market: MarketType) -> String {
    let mut section = "## Output\n\n\
        Answer with one JSON object and nothing else: no text before it or after it, and no code \
        fence. It holds these fields and no other:\n\n"
        .to_owned();
    for field in fields(role, market) {
        // Writing to a `String` does not fail.
        let _ = writeln!(
            section,
            "- `{}`: {}. {} {}",
            field.name,
            field.kind.said(),
            field.when.said(),
            field.meaning
        );
    }
    section.push_str(
        "\nA field that does not apply is left out. An answer of any other form is not used, and \
         counts as no answer.",
    );
    section
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(role: Role, market: MarketType) -> Vec<&'static str> {
        let fields = fields(role, market);
        fields.iter().map(|field| field.name).collect()
    }

    fn field(role: Role, market: MarketType, name: &str) -> Field {
        let fields = fields(role, market);
        let found = fields.into_iter().find(|field| field.name == name);
        found.unwrap_or_else(|| panic!("{role} on {market} has no `{name}`"))
    }

    fn words(kind: &Kind) -> Vec<&str> {
        match kind {
            Kind::OneOf(words) => words.iter().map(String::as_str).collect(),
            other => panic!("{other:?} is not one of a few words"),
        }
    }

    /// DEC-005: every role's output includes a stance, a confidence between
    /// 0 and 1 and a short rationale.
    #[test]
    fn every_role_gives_a_stance_a_confidence_and_a_rationale() {
        for market in MarketType::ALL {
            for role in Role::ALL {
                let fields = fields(role, market);
                assert_eq!(
                    fields[..3]
                        .iter()
                        .map(|field| field.name)
                        .collect::<Vec<_>>(),
                    ["stance", "confidence", "rationale"],
                    "{role} on {market}"
                );
                assert!(fields[..3].iter().all(|field| field.when == When::Always));
                assert_eq!(
                    words(&fields[0].kind),
                    ["bullish", "bearish", "neutral"],
                    "{role} on {market}"
                );
                assert_eq!(fields[1].kind, Kind::Share);
                assert_eq!(fields[2].kind, Kind::Text(600));
                // No field is named twice.
                let mut names: Vec<_> = fields.iter().map(|field| field.name).collect();
                names.sort_unstable();
                names.dedup();
                assert_eq!(names.len(), fields.len(), "{role} on {market}");
            }
            // The analysts give nothing more.
            for role in [Role::MarketAnalyst, Role::SentimentNewsAnalyst] {
                assert_eq!(names(role, market).len(), 3, "{role} on {market}");
            }
        }
    }

    /// DEC-007: the Strategist proposes one action, and a proposal to open
    /// has its entry, its stop-loss, its take-profit and, on Futures, its
    /// leverage. PRM-003: on Spot there is no short and no leverage.
    #[test]
    fn the_strategist_proposes_one_action_with_what_belongs_to_it() {
        let futures = MarketType::Futures;
        assert_eq!(
            names(Role::Strategist, futures)[3..],
            [
                "action",
                "entry_type",
                "entry_price",
                "stop_loss",
                "take_profit",
                "leverage"
            ]
        );
        // The actions of a decision record, all five.
        let action = field(Role::Strategist, futures, "action");
        assert_eq!(action.when, When::Always);
        assert_eq!(
            words(&action.kind),
            ["open_long", "open_short", "close", "adjust", "hold"]
        );
        let opens = vec!["open_long".to_owned(), "open_short".to_owned()];
        let entry = field(Role::Strategist, futures, "entry_type");
        assert_eq!(words(&entry.kind), ["market", "limit"]);
        assert_eq!(entry.when, When::With("action", opens.clone()));
        let price = field(Role::Strategist, futures, "entry_price");
        assert_eq!(price.kind, Kind::Price);
        assert_eq!(
            price.when,
            When::With("entry_type", vec!["limit".to_owned()])
        );
        let places = vec![
            "open_long".to_owned(),
            "open_short".to_owned(),
            "adjust".to_owned(),
        ];
        for name in ["stop_loss", "take_profit"] {
            let level = field(Role::Strategist, futures, name);
            assert_eq!(level.kind, Kind::Price, "{name}");
            assert_eq!(level.when, When::With("action", places.clone()), "{name}");
        }
        let leverage = field(Role::Strategist, futures, "leverage");
        assert_eq!(leverage.kind, Kind::Whole);
        assert_eq!(leverage.when, When::With("action", opens));

        // On Spot the agent buys and sells, and that is all.
        let spot = MarketType::Spot;
        assert_eq!(
            names(Role::Strategist, spot)[3..],
            [
                "action",
                "entry_type",
                "entry_price",
                "stop_loss",
                "take_profit"
            ]
        );
        assert_eq!(
            words(&field(Role::Strategist, spot, "action").kind),
            ["open_long", "close", "adjust", "hold"]
        );
        let buys = vec!["open_long".to_owned()];
        assert_eq!(
            field(Role::Strategist, spot, "entry_type").when,
            When::With("action", buys)
        );
        assert_eq!(
            field(Role::Strategist, spot, "stop_loss").when,
            When::With("action", vec!["open_long".to_owned(), "adjust".to_owned()])
        );
        let section = section(Role::Strategist, spot);
        assert!(!section.contains("open_short"), "{section}");
        assert!(!section.contains("leverage"), "{section}");
        assert!(!section.contains("short"), "{section}");
    }

    /// DEC-008: the Risk Reviewer approves, approves with reduced risk or
    /// rejects, with reasons.
    #[test]
    fn the_risk_reviewer_returns_a_verdict_with_its_reasons() {
        for market in MarketType::ALL {
            assert_eq!(
                names(Role::RiskReviewer, market)[3..],
                ["verdict", "reasons", "risk_per_trade_percent"]
            );
            let verdict = field(Role::RiskReviewer, market, "verdict");
            assert_eq!(verdict.when, When::Always);
            assert_eq!(
                words(&verdict.kind),
                ["approve", "approve_reduced", "reject"]
            );
            let reasons = field(Role::RiskReviewer, market, "reasons");
            assert_eq!(reasons.when, When::Always);
            assert_eq!(
                reasons.kind,
                Kind::Texts {
                    most: 5,
                    longest: 200
                }
            );
            let reduced = field(Role::RiskReviewer, market, "risk_per_trade_percent");
            assert_eq!(reduced.kind, Kind::Percent);
            assert_eq!(
                reduced.when,
                When::With("verdict", vec!["approve_reduced".to_owned()])
            );
        }
    }

    /// A field depends only on a field that the answer always holds, or on
    /// one that comes before it, and on words which that field can hold: an
    /// answer is checked from its first field to its last.
    #[test]
    fn a_field_depends_on_a_field_before_it() {
        for market in MarketType::ALL {
            for role in Role::ALL {
                let fields = fields(role, market);
                for (at, field) in fields.iter().enumerate() {
                    let When::With(on, values) = &field.when else {
                        continue;
                    };
                    let before = fields[..at].iter().find(|before| before.name == *on);
                    let before = before.unwrap_or_else(|| panic!("{} on {on}", field.name));
                    let known = words(&before.kind);
                    assert!(!values.is_empty(), "{}", field.name);
                    for value in values {
                        assert!(known.contains(&value.as_str()), "{}: {value}", field.name);
                    }
                }
            }
        }
    }

    /// PRM-005: the section says the format in full, as the table has it.
    #[test]
    fn the_section_is_written_from_the_fields() {
        let section = section(Role::Strategist, MarketType::Futures);
        assert!(section.starts_with("## Output\n\nAnswer with one JSON object and nothing else"));
        for line in [
            "- `stance`: one of \"bullish\", \"bearish\", \"neutral\". Always. ",
            "- `confidence`: a number from 0 to 1. Always. How sure you are of your proposal.",
            "- `rationale`: a text of at most 600 characters. Always. ",
            "- `action`: one of \"open_long\", \"open_short\", \"close\", \"adjust\", \"hold\". \
             Always. ",
            "- `entry_type`: one of \"market\", \"limit\". Only when `action` is \"open_long\" or \
             \"open_short\". ",
            "- `entry_price`: a price of the pair, as a string of digits with a decimal point \
             where it has a fraction, such as \"67123.5\". Only when `entry_type` is \"limit\". ",
            "- `stop_loss`: a price of the pair, ",
            "Only when `action` is \"open_long\", \"open_short\" or \"adjust\". ",
            "- `leverage`: a whole number of 1 or more. Only when `action` is \"open_long\" or \
             \"open_short\". ",
        ] {
            assert!(section.contains(line), "`{line}` is not in:\n{section}");
        }
        assert!(section.ends_with("counts as no answer."), "{section}");

        let section = super::section(Role::RiskReviewer, MarketType::Spot);
        for line in [
            "- `verdict`: one of \"approve\", \"approve_reduced\", \"reject\". Always. ",
            "- `reasons`: a list of 1 to 5 texts, each of at most 200 characters. Always. ",
            "- `risk_per_trade_percent`: a percentage above 0, as a number: 1.5 is 1.5%. Only \
             when `verdict` is \"approve_reduced\". ",
        ] {
            assert!(section.contains(line), "`{line}` is not in:\n{section}");
        }
        // One line for each field, in every prompt.
        for market in MarketType::ALL {
            for role in Role::ALL {
                let section = super::section(role, market);
                let lines = section.lines().filter(|line| line.starts_with("- `"));
                assert_eq!(lines.count(), fields(role, market).len());
            }
        }
    }

    #[test]
    fn words_are_listed_as_a_person_reads_them() {
        let words = |words: &[&str]| {
            any_of(
                &words
                    .iter()
                    .map(|word| (*word).to_owned())
                    .collect::<Vec<_>>(),
            )
        };
        assert_eq!(words(&[]), "");
        assert_eq!(words(&["limit"]), "\"limit\"");
        assert_eq!(words(&["a", "b"]), "\"a\" or \"b\"");
        assert_eq!(words(&["a", "b", "c"]), "\"a\", \"b\" or \"c\"");
    }
}

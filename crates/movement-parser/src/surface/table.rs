//! The spelling table: every built-in as the tree names it (the spelling of
//! the older language, which the checkers and engines read) beside its
//! spelling (plans/naming-rethink-2026-10-14/
//! 5_design.md §2). It is the one source of truth: the current grammar reads new
//! spellings through it, the refusals of old spellings write their fixes from
//! it, both checkers name built-ins in a program's own spelling through it,
//! and the TypeScript reads it through the WASM (`surface_table`).

use serde::Serialize;

use crate::lowering::expression::SortCompare;

/// How a current-spelling call's arguments map onto the canonical call's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Shape {
    /// The same arguments in the same order.
    Same,
    /// `map(xs, f, settings)` is `MAP(xs, settings, f)`.
    SettingsLast,
    /// `reduce(xs, f, init)` is `REDUCE(xs, init, f)`.
    ReduceOrder,
    /// Two values before the function: `List.map2(a, b, f, settings)` is
    /// `MAP2(a, b, settings, f)`, `Number.range(from, to, f, start)` is
    /// `RANGE(from, to, start, f)`.
    SecondBeforeFunction,
    /// `sort(xs, { order })` is `SORT(xs, DESC)`; with a key function,
    /// `sort(xs, f, { order })` is `SORTBY(xs, { order }, f)` (`SORT_BY`).
    /// A typed sort's order is text: `Number.sort(xs, { order: "desc" })` is
    /// `NUMBER.SORT(xs, "desc")`, and by a key function its op is
    /// `SORTBY_NUMBER` (`TYPED_SORTS`).
    SortKey,
    /// `ai(p, { tier: t })` is `AI(p, t)`.
    AiTier,
    /// `callback(() => f(x))` is `callback(f(x))`.
    CallbackClosure,
    /// `Text.includes(t, v)` is `t CONTAINS v`.
    Contains,
    /// `List.includes(xs, v)` is `v IN xs`.
    ListIncludes,
    /// `Json.stringify(v)` is `TEXT.SERIALISE(v, "JSON")`.
    JsonStringify,
    /// No current-spelling call: `ISNULL(x)` is `x == null`.
    NullTest,
    /// No current-spelling call: `AT(xs, i)` is `xs[i]`.
    Index,
    /// `exists` takes a walk, a name or a field read off one; `EXISTS(value)` of anything else is `value != null`.
    ExistsWalk,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Spelling {
    /// The built-in as the tree names it: `UPPER`, `DATE.TODAY`.
    pub canonical: &'static str,
    /// Its spelling outside walk brackets: `Text.upper`,
    /// `map`. A current spelling that is not a call (`== null`, `xs[i]`) is
    /// written as the shape shows it.
    pub current: &'static str,
    pub shape: Shape,
    /// Only the old spelling reads this row (a second old name for one new
    /// function, or a built-in whose current-spelling form is not a call).
    #[serde(rename = "oldOnly")]
    pub old_only: bool,
    /// Only the new spelling reads this row (a current-spelling function whose canonical
    /// form is an operator or another call's special case).
    #[serde(rename = "newOnly")]
    pub new_only: bool,
    /// A spelling this release refuses by name (`List.sum`): still read into
    /// the tree it always named, so the checker can type its arguments and
    /// choose its rewrite (`retired_message` is what it says where it
    /// cannot), but no longer one a program is taught or offered.
    pub retired: bool,
    /// Retired with no successor, and refused by the checker by the kind of
    /// tree it reads into (`ai`, removed in 0.17), which is where the
    /// refusal is said once: the parser reads it and says nothing.
    pub removed: bool,
    /// Where the old call answered otherwise for a value the rename's
    /// function takes, what it did (one clause): the rename is made only
    /// when asked (`--all`). Never read by the parser, which reads both
    /// names into one tree.
    #[serde(skip)]
    pub did: Option<&'static str>,
}

const fn row(canonical: &'static str, current: &'static str, shape: Shape) -> Spelling {
    Spelling { canonical, current, shape, old_only: false, new_only: false, retired: false, removed: false, did: None }
}

const fn old(canonical: &'static str, current: &'static str, shape: Shape) -> Spelling {
    Spelling { canonical, current, shape, old_only: true, new_only: false, retired: false, removed: false, did: None }
}

/// An old name whose rename is not a respelling: see `Spelling::did`.
const fn old_asked(canonical: &'static str, current: &'static str, shape: Shape, did: &'static str) -> Spelling {
    Spelling { canonical, current, shape, old_only: true, new_only: false, retired: false, removed: false, did: Some(did) }
}

const fn new(canonical: &'static str, current: &'static str, shape: Shape) -> Spelling {
    Spelling { canonical, current, shape, old_only: false, new_only: true, retired: false, removed: false, did: None }
}

const fn retired(canonical: &'static str, current: &'static str, shape: Shape) -> Spelling {
    Spelling { canonical, current, shape, old_only: false, new_only: false, retired: true, removed: false, did: None }
}

/// A second tree name of a retired spelling (`SORTBY`, `sort` by a
/// function key): refused as the spelling it names is.
const fn old_retired(canonical: &'static str, current: &'static str, shape: Shape) -> Spelling {
    Spelling { canonical, current, shape, old_only: true, new_only: false, retired: true, removed: false, did: None }
}

/// A built-in removed with no successor (`Spelling::removed`).
const fn removed(canonical: &'static str, current: &'static str, shape: Shape) -> Spelling {
    Spelling { canonical, current, shape, old_only: false, new_only: false, retired: true, removed: true, did: None }
}

/// What a retired spelling's refusal says where the checker cannot say more
/// (it rewrites the message, with a fix, where the argument's type tells
/// which function the call is now): `written` as the program wrote it. It
/// says only what holds whatever the argument is: the name is retired, and
/// what replaces it.
pub fn retired_message(row: &Spelling, written: &str) -> String {
    match retirement(row.canonical) {
        Some(retirement) => format!("the retired spelling `{written}` is {}", retirement.replaced_by()),
        None => format!("the retired spelling `{written}` is refused by name in this release"),
    }
}

// ── What a retired spelling is now ──
//
// One table: per retired spelling, the function that replaces it for each
// type of member its list may hold. The parser's default refusal, the
// checker's typed rewrite and its member rule all read it, so a successor is
// added by adding a row (`Date.earliest` for `MIN` is one more `Successor`).

/// What a list holds, as a function that takes a list of one type names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberType {
    Number,
    Text,
    Boolean,
    Date,
    Datetime,
}

impl MemberType {
    /// The members, as a message names them.
    pub fn plural(self) -> &'static str {
        match self {
            MemberType::Number => "numbers",
            MemberType::Text => "text",
            MemberType::Boolean => "booleans",
            MemberType::Date => "dates",
            MemberType::Datetime => "date and times",
        }
    }

    /// One member already named, as a message says it again: "the number".
    pub fn the(self) -> &'static str {
        match self {
            MemberType::Number => "the number",
            MemberType::Text => "text",
            MemberType::Boolean => "the boolean",
            MemberType::Date => "the date",
            MemberType::Datetime => "the date and time",
        }
    }

    /// The list, as a message names it: "a list of numbers".
    pub fn list(self) -> String {
        format!("a list of {}", self.plural())
    }

    /// One member, as a message names it: "a number".
    pub fn one(self) -> &'static str {
        match self {
            MemberType::Number => "a number",
            MemberType::Text => "text",
            MemberType::Boolean => "a boolean",
            MemberType::Date => "a date",
            MemberType::Datetime => "a date and time",
        }
    }
}

/// Whether a successor answers what the retired call answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keeps {
    /// Over every list of its members' type: the rename is applied unasked.
    Always,
    /// `Always`, and the message adds one clause (`also`) after the rewrite:
    /// what else reads the same.
    Same { also: &'static str },
    /// Over no list of these members: the old call did what `did` says, so
    /// the rename is made only when asked (`--all`).
    Never { did: &'static str },
}

impl Keeps {
    /// What changes when the rename is made, in one clause, or `None` where
    /// nothing does (the rename is safe).
    pub fn change(self) -> Option<String> {
        match self {
            Keeps::Always | Keeps::Same { .. } => None,
            Keeps::Never { did } => Some(format!("the old call {did}, so `listen-fire upgrade --all` applies it")),
        }
    }

    /// The clause a safe rename adds to its message, where the row has one.
    pub fn also(self) -> Option<&'static str> {
        match self {
            Keeps::Same { also } => Some(also),
            Keeps::Always | Keeps::Never { .. } => None,
        }
    }
}

/// What the retired call over a list of text is now, where no successor
/// takes text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverText {
    /// The old call read each member as a number: the remedy converts them.
    Converted,
    /// The smallest (or, `descending`, the largest) of text, which no fold
    /// answers: the remedy sorts them (`Text.sort`) and takes the first. No
    /// fix: the answer is text, where the old call answered a number.
    Ordered { descending: bool },
}

/// How a successor is written in the retired call's place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Now {
    /// The function of this canonical name (`NUMBER.SUM`; `spell` gives the
    /// program's), over the arguments as written.
    Function(&'static str),
    /// The function of this canonical name, with these arguments written
    /// after the one given: `Date.format(d, "YYYY-MM-DD")`.
    FunctionThen(&'static str, &'static str),
    /// The first function over the second over the value:
    /// `DateTime.toDate(DateTime.parse(x))`.
    FunctionOf(&'static str, &'static str),
    /// The argument itself, the call dropped: text is its own text.
    Itself,
}

impl Now {
    /// The function it calls, by its canonical name.
    pub fn function(self) -> Option<&'static str> {
        match self {
            Now::Function(f) | Now::FunctionThen(f, _) | Now::FunctionOf(f, _) => Some(f),
            Now::Itself => None,
        }
    }

    /// What is written before and after the value it is given:
    /// (`Number.toText(`, `)`), (`Date.format(`, `, "YYYY-MM-DD")`), or
    /// nothing either side.
    pub fn around(self) -> (String, String) {
        match self {
            Now::Function(f) => (format!("{}(", spell(f)), ")".into()),
            Now::FunctionThen(f, then) => (format!("{}(", spell(f)), format!(", {then})")),
            Now::FunctionOf(outer, inner) => (format!("{}({}(", spell(outer), spell(inner)), "))".into()),
            Now::Itself => (String::new(), String::new()),
        }
    }

    /// It written over `value`, as written: `Number.toText(x)`,
    /// `Date.format(x, "YYYY-MM-DD")`, `x`.
    pub fn over(self, value: &str) -> String {
        let (before, after) = self.around();
        format!("{before}{value}{after}")
    }

    /// As a message names it: "`Number.sum`", "`Date.format(…,
    /// "YYYY-MM-DD")`", "the value itself".
    pub fn named(self) -> String {
        match self {
            Now::Itself => "the value itself".into(),
            Now::Function(f) => format!("`{}`", spell(f)),
            Now::FunctionThen(..) | Now::FunctionOf(..) => format!("`{}`", self.over("…")),
        }
    }
}

#[derive(Debug)]
pub struct Successor {
    pub members: MemberType,
    pub now: Now,
    pub keeps: Keeps,
}

/// What a retired call reads: a list, for its members' type (`List.sum`),
/// or one value, for its own (`Text.from`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reads {
    Members,
    Value,
}

/// What the call a row names did with one value of a type no successor
/// takes, as a clause after it (`Reads::Value`): "always answered absent".
#[derive(Debug)]
pub struct Unread {
    pub of: MemberType,
    pub did: &'static str,
}

/// The successor a value the checker cannot type is given (that of `as_`),
/// made only when asked, and what the old call did that it does not.
#[derive(Debug)]
pub struct Untyped {
    pub as_: MemberType,
    pub did: &'static str,
}

#[derive(Debug)]
pub struct Retirement {
    /// The retired row's canonical name (`SUM`); for `NUMBER_PARSE`, the
    /// current row whose reading of another type it says.
    pub canonical: &'static str,
    pub reads: Reads,
    pub successors: &'static [Successor],
    pub over_text: OverText,
    pub unread: &'static [Unread],
    pub untyped: Option<Untyped>,
}

impl Retirement {
    /// The successor for a list of `members`, or (`Reads::Value`) for one
    /// value of that type.
    pub fn successor(&self, members: MemberType) -> Option<&'static Successor> {
        self.successors.iter().find(|s| s.members == members)
    }

    /// What the call did with one value of `of`, where no successor takes it.
    pub fn unread(&self, of: MemberType) -> Option<&'static str> {
        self.unread.iter().find(|u| u.of == of).map(|u| u.did)
    }

    /// What it reads of `members`: "a list of numbers", or "a number".
    fn of(&self, members: MemberType) -> String {
        match self.reads {
            Reads::Members => members.list(),
            Reads::Value => members.one().to_string(),
        }
    }

    /// "replaced by `Number.sum`, which takes a list of numbers"; with more
    /// than one successor, "replaced by `Number.smallest` for a list of
    /// numbers, `Date.earliest` for a list of dates or …".
    pub fn replaced_by(&self) -> String {
        let named = match self.successors {
            [one] => format!("{}, which takes {}", one.now.named(), self.of(one.members)),
            many => {
                let each: Vec<String> = many.iter().map(|s| format!("{} for {}", s.now.named(), self.of(s.members))).collect();
                match each.split_last() {
                    Some((last, [])) => last.clone(),
                    Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
                    None => String::new(),
                }
            }
        };
        format!("replaced by {named}")
    }

    /// Its successors by name alone: "`Number.sort`, `Text.sort`,
    /// `Date.sort` or `DateTime.sort`".
    pub fn named(&self) -> String {
        let each: Vec<String> = self.successors.iter().map(|s| s.now.named()).collect();
        match each.split_last() {
            Some((last, [])) => last.clone(),
            Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
            None => String::new(),
        }
    }
}

/// `List.avg`, `List.min` and `List.max` read an absent member as 0 (`AVG`
/// counted it in its divisor too), and all four read a member that is no
/// number (arithmetic past the largest number makes one) as 0 or answered a
/// number that is not one for it, where each successor answers absent.
/// `List.min` and `List.max` read a date as a number, which no
/// date reads as, so over dates they never answered a date. `sort` compared
/// two numbers as numbers and anything else as text: the order of text, but
/// not of numbers (a number field holding text, an empty text say, was
/// compared as text, and a number that is not one, which arithmetic past the
/// largest number makes, sat among the others and now goes last), not of
/// dates (a date field holding the empty text sat first and now goes after
/// every date), and not of date and times,
/// whose text differs in precision and offset (`…T10:00:00.5Z` is before
/// `…T10:00:00Z` as text). Its successor is the sort of the members' type,
/// or of what its function answers.
pub const RETIREMENTS: &[Retirement] = &[
    Retirement {
        canonical: "SUM",
        reads: Reads::Members,
        successors: &[Successor { members: MemberType::Number, now: Now::Function("NUMBER.SUM"), keeps: Keeps::Never { did: SUM_DIFFERS } }],
        over_text: OverText::Converted,
        unread: &[],
        untyped: None,
    },
    Retirement {
        canonical: "AVG",
        reads: Reads::Members,
        successors: &[Successor { members: MemberType::Number, now: Now::Function("NUMBER.AVERAGE"), keeps: Keeps::Never { did: AVG_DIFFERS } }],
        over_text: OverText::Converted,
        unread: &[],
        untyped: None,
    },
    Retirement {
        canonical: "MIN",
        reads: Reads::Members,
        successors: &[
            Successor { members: MemberType::Number, now: Now::Function("NUMBER.SMALLEST"), keeps: Keeps::Never { did: MIN_DIFFERS } },
            Successor { members: MemberType::Date, now: Now::Function("DATE.EARLIEST"), keeps: Keeps::Never { did: NEVER_A_DATE } },
            Successor { members: MemberType::Datetime, now: Now::Function("DATETIME.EARLIEST"), keeps: Keeps::Never { did: NEVER_A_DATE } },
        ],
        over_text: OverText::Ordered { descending: false },
        unread: &[],
        untyped: None,
    },
    Retirement {
        canonical: "MAX",
        reads: Reads::Members,
        successors: &[
            Successor { members: MemberType::Number, now: Now::Function("NUMBER.LARGEST"), keeps: Keeps::Never { did: MAX_DIFFERS } },
            Successor { members: MemberType::Date, now: Now::Function("DATE.LATEST"), keeps: Keeps::Never { did: NEVER_A_DATE } },
            Successor { members: MemberType::Datetime, now: Now::Function("DATETIME.LATEST"), keeps: Keeps::Never { did: NEVER_A_DATE } },
        ],
        over_text: OverText::Ordered { descending: true },
        unread: &[],
        untyped: None,
    },
    Retirement {
        canonical: "SORT",
        reads: Reads::Members,
        successors: &[
            Successor { members: MemberType::Number, now: Now::Function("NUMBER.SORT"), keeps: Keeps::Never { did: NOT_A_NUMBER_SORTED } },
            Successor { members: MemberType::Text, now: Now::Function("TEXT.SORT"), keeps: Keeps::Always },
            Successor { members: MemberType::Date, now: Now::Function("DATE.SORT"), keeps: Keeps::Never { did: EMPTY_DATE_SORTED } },
            Successor { members: MemberType::Datetime, now: Now::Function("DATETIME.SORT"), keeps: Keeps::Never { did: "compared them as text, which can order them differently" } },
        ],
        // Text has a successor of its own.
        over_text: OverText::Converted,
        unread: &[],
        untyped: None,
    },
    TEXT_FROM,
    DATE_FROM,
    DATETIME_FROM,
];

/// `Text.from`'s row: how one value of each type is written as text, read
/// by name (`as_text`), never by where it is listed or by what it reads.
const TEXT_FROM: Retirement = Retirement {
    canonical: "TOSTRING",
    reads: Reads::Value,
    successors: &[
        Successor { members: MemberType::Text, now: Now::Itself, keeps: Keeps::Always },
        Successor { members: MemberType::Number, now: Now::Function("NUMBER.TO_TEXT"), keeps: Keeps::Never { did: EMPTY_NUMBER_WRITTEN } },
        Successor { members: MemberType::Boolean, now: Now::Function("BOOLEAN.TO_TEXT"), keeps: Keeps::Never { did: EMPTY_BOOLEAN_WRITTEN } },
        Successor { members: MemberType::Date, now: Now::FunctionThen("DATE.FORMAT", "\"YYYY-MM-DD\""), keeps: Keeps::Never { did: EMPTY_DATE_WRITTEN } },
        Successor {
            members: MemberType::Datetime,
            now: Now::Function("DATE.FORMAT_ISO"),
            keeps: Keeps::Never { did: "kept the text as it was held, where `DateTime.toIso` writes it in UTC" },
        },
    ],
    over_text: OverText::Converted,
    unread: &[],
    untyped: None,
};

/// A date field a module hands back empty (`""`, as a sheet does for an empty
/// cell) reaches a run as the empty text, not as absent. Every old call read
/// it as no date and answered absent.
const EMPTY_DATE_HANDED_ON: &str = "answered absent for a date field that holds no readable date (an empty text, say), where the value itself is handed on as it is held";
const EMPTY_DATE_WRITTEN: &str = "wrote a date field that holds an empty text as that empty text, where `Date.format` answers absent for it";
/// What the four folds answer otherwise for a list of numbers: a member
/// that is no number (arithmetic past the largest number makes one, and a
/// module may hand back text for a number) and an absent member. Over every
/// other list they answer alike (`stdlib` `the_number_folds_answer_what_the_old_folds_did_over_numbers`).
const SUM_DIFFERS: &str = "added a member that is no number as 0 (arithmetic past the largest number makes one), and answered the sum of an infinity and its opposite as a number that is not one, where `Number.sum` answers absent for both";
const AVG_DIFFERS: &str = "counted an absent member as 0 and in the divisor, and a member that is no number as 0, where `Number.average` skips an absent member and answers absent for a member that is no number";
const MIN_DIFFERS: &str = "read an absent member as 0, and answered a number that is not one where a member is no number, where `Number.smallest` skips an absent member and answers absent for a member that is no number";
const MAX_DIFFERS: &str = "read an absent member as 0, and answered a number that is not one where a member is no number, where `Number.largest` skips an absent member and answers absent for a member that is no number";
const EMPTY_NUMBER_WRITTEN: &str = "wrote a number field that holds an empty text as that empty text, where `Number.toText` writes \"0\"";
const EMPTY_BOOLEAN_WRITTEN: &str = "wrote a boolean field that holds an empty text as that empty text, where `Boolean.toText` writes \"false\"";
const EMPTY_DATE_SORTED: &str = "put a date field that holds an empty text first, where `Date.sort` puts it after every date";
const NOT_A_NUMBER_SORTED: &str = "compared a number field that holds text (an empty text, say) as text, and left a number that is not one (arithmetic past the largest number makes one) among the others, where `Number.sort` reads the text as a number and puts a number that is not one last";
const EMPTY_DATE_FAILS: &str = "answered absent for a date field that holds no readable date (an empty text, say), where `DateTime.at` fails the run";

/// `Date.from`'s row: one value of each type as a date. Text is read as a
/// date and time and its date taken in UTC, as the old call read it (one
/// evaluation: `datetime.to_date` is the old `date` arm). A number was read
/// as milliseconds since 1970, which 0.17 reads no number as.
const DATE_FROM: Retirement = Retirement {
    canonical: "DATE",
    reads: Reads::Value,
    successors: &[
        Successor { members: MemberType::Date, now: Now::Itself, keeps: Keeps::Never { did: EMPTY_DATE_HANDED_ON } },
        Successor { members: MemberType::Datetime, now: Now::Function("DATETIME.TO_DATE"), keeps: Keeps::Always },
        Successor {
            members: MemberType::Text,
            now: Now::FunctionOf("DATETIME.TO_DATE", "DATETIME.PARSE"),
            keeps: Keeps::Same { also: "where the text holds only a date, `Date.parse(…)` reads the same" },
        },
    ],
    over_text: OverText::Converted,
    unread: &[
        Unread { of: MemberType::Number, did: "read it as milliseconds since 1970, and 0.17 reads no number as a date" },
        Unread { of: MemberType::Boolean, did: "always answered absent" },
    ],
    untyped: Some(Untyped { as_: MemberType::Text, did: "a number arriving at run time was read as milliseconds since 1970" }),
};

/// `DateTime.from`'s row: one value of each type as a date and time. A
/// date is midnight UTC; text is read as `DateTime.parse` reads it (one
/// evaluation); a date and time was written again in UTC, where the value
/// itself is kept as it is held (the instant the same, the text and `==`
/// not).
const DATETIME_FROM: Retirement = Retirement {
    canonical: "DATETIME",
    reads: Reads::Value,
    successors: &[
        Successor { members: MemberType::Date, now: Now::FunctionThen("DATETIME.AT", "\"00:00\", \"UTC\""), keeps: Keeps::Never { did: EMPTY_DATE_FAILS } },
        Successor { members: MemberType::Datetime, now: Now::Itself, keeps: Keeps::Never { did: "rewrote its text in UTC, where the value itself is kept as it is held" } },
        Successor { members: MemberType::Text, now: Now::Function("DATETIME.PARSE"), keeps: Keeps::Always },
    ],
    over_text: OverText::Converted,
    unread: &[
        Unread { of: MemberType::Number, did: "read it as milliseconds since 1970, and 0.17 reads no number as a date and time" },
        Unread { of: MemberType::Boolean, did: "always answered absent" },
    ],
    untyped: Some(Untyped { as_: MemberType::Text, did: "a number arriving at run time was read as milliseconds since 1970" }),
};

/// `Number.parse` given one value of a type other than text: a number is
/// its own number, except an infinite one (`big * 10`), which the call
/// answered absent; it read every boolean and date as no number.
const NUMBER_PARSE: Retirement = Retirement {
    canonical: "NUMBER",
    reads: Reads::Value,
    successors: &[Successor {
        members: MemberType::Number,
        now: Now::Itself,
        keeps: Keeps::Never {
            did: "answered absent for an infinite number (one past the largest a number holds), and read a number out of a number field a module handed back as text (7 for \"7\", absent for \"\"), where the value itself is kept as it is held",
        },
    }],
    over_text: OverText::Converted,
    unread: &[
        Unread { of: MemberType::Boolean, did: "always answered absent: write `… ? 1 : 0` if a number was meant" },
        Unread { of: MemberType::Date, did: "always answered absent" },
        Unread { of: MemberType::Datetime, did: "always answered absent" },
    ],
    untyped: None,
};

/// What one value of each type is as `of`: the row that says it, read by
/// the type (a function that reads a value as `of` and is given one of
/// another type names its successor). Text is `Text.from`'s row.
pub fn as_type(of: MemberType) -> Option<&'static Retirement> {
    match of {
        MemberType::Text => Some(&TEXT_FROM),
        MemberType::Number => Some(&NUMBER_PARSE),
        MemberType::Date => Some(&DATE_FROM),
        MemberType::Datetime => Some(&DATETIME_FROM),
        MemberType::Boolean => None,
    }
}

/// How one value of `of` is written as text: what the retired `Text.from`
/// of it is now. The one place that says it (`Text.from`'s rewrite, and the
/// remedy of every function that takes text and is given another type).
/// Text is its own; a date is ten characters of ISO text, so its text is
/// its `Date.format` with that pattern; a date and time's text in UTC is
/// not the text it was held as (`Keeps::Never`).
pub fn as_text(of: MemberType) -> &'static Successor {
    TEXT_FROM.successor(of).expect("a text for one value of each type")
}

/// What a function that takes one date, or one date and time, writes for a
/// value of another type: the argument wrapped in the function that reads
/// it as the type taken (`now`), and the call renamed where another
/// function answers what the old call did with it (`Date.format` of a date
/// and time is `DateTime.format`). One row per function and type given: the
/// old call answered each alike for text that is a date written at its
/// start, unlike a date and time (the UTC day is not the written day).
#[derive(Debug)]
pub struct Takes {
    /// The function's canonical name (`DATE.ADD_DAYS`).
    pub function: &'static str,
    /// The callee written in place of the function's own.
    pub callee: Option<&'static str>,
    /// How the argument is written (`now`) and whether the old call
    /// answered alike (`keeps`) for a value of the type `members`.
    pub successor: Successor,
}

const DAY_WRITTEN: &str = "read the date written at its start, where `DateTime.toDate` takes the date in UTC";
const DAY_UNREAD: &str = "failed the run for text that reads as no date, where `Date.parse` makes the answer absent";

const fn takes(function: &'static str, members: MemberType, callee: Option<&'static str>, now: Now, keeps: Keeps) -> Takes {
    Takes { function, callee, successor: Successor { members, now, keeps } }
}

const TAKES: &[Takes] = &[
    takes("DATE.ADD_DAYS", MemberType::Text, None, Now::Function("DATE.PARSE"), Keeps::Always),
    takes("DATE.ADD_DAYS", MemberType::Datetime, None, Now::Function("DATETIME.TO_DATE"), Keeps::Never { did: DAY_WRITTEN }),
    takes("DATE.DAYS_BETWEEN", MemberType::Text, None, Now::Function("DATE.PARSE"), Keeps::Always),
    takes("DATE.DAYS_BETWEEN", MemberType::Datetime, None, Now::Function("DATETIME.TO_DATE"), Keeps::Never { did: DAY_WRITTEN }),
    takes("DATETIME.AT", MemberType::Text, None, Now::Function("DATE.PARSE"), Keeps::Never { did: DAY_UNREAD }),
    takes("DATETIME.AT", MemberType::Datetime, None, Now::Function("DATETIME.TO_DATE"), Keeps::Never { did: DAY_WRITTEN }),
    takes("DATE.FORMAT", MemberType::Text, Some("DATETIME.FORMAT"), Now::Function("DATETIME.PARSE"), Keeps::Always),
    takes("DATE.FORMAT", MemberType::Datetime, Some("DATETIME.FORMAT"), Now::Itself, Keeps::Always),
    takes("DATE.FORMAT_ISO", MemberType::Text, None, Now::Function("DATETIME.PARSE"), Keeps::Always),
    takes("DATE.FORMAT_ISO", MemberType::Date, None, Now::FunctionThen("DATETIME.AT", "\"00:00\", \"UTC\""), Keeps::Never { did: EMPTY_DATE_FAILS }),
];

/// The row of `function` (a canonical name, in any letter case) for a value
/// of the type `given`.
pub fn takes_row(function: &str, given: MemberType) -> Option<&'static Takes> {
    TAKES.iter().find(|row| row.function.eq_ignore_ascii_case(function) && row.successor.members == given)
}

const NEVER_A_DATE: &str = "never answered a date";

/// The function of the same family as `function` (a successor in
/// `RETIREMENTS`, or a typed sort, by its canonical name) that takes a list
/// of `members`: `DATETIME.LATEST` for `DATE.LATEST` and date and times,
/// `NUMBER.SORT` for `TEXT.SORT` and numbers.
pub fn sibling(function: &str, members: MemberType) -> Option<&'static str> {
    if TYPED_SORTS.iter().any(|s| s.plain.eq_ignore_ascii_case(function)) {
        return TYPED_SORTS.iter().find(|s| s.members == members).map(|s| s.plain);
    }
    let family = RETIREMENTS.iter().find(|r| r.successors.iter().any(|s| s.now.function().is_some_and(|f| f.eq_ignore_ascii_case(function))))?;
    family.successor(members).and_then(|s| s.now.function())
}

/// What replaces the retired built-in the tree calls `canonical`, in any
/// letter case: also by a second tree name of it (`SORTBY` is `SORT`'s).
pub fn retirement(canonical: &str) -> Option<&'static Retirement> {
    RETIREMENTS.iter().find(|r| r.canonical.eq_ignore_ascii_case(canonical)).or_else(|| {
        let row = by_canonical(canonical).filter(|row| row.old_only && row.retired)?;
        let named = SPELLINGS.iter().find(|s| !s.old_only && s.current == row.current)?;
        RETIREMENTS.iter().find(|r| r.canonical == named.canonical)
    })
}

use Shape::*;

/// The tree's name for `sort` by a function key: a
/// collection op like `GROUPBY`. The language does not read it as written; it is an
/// old spelling of `sort`.
pub const SORT_BY: &str = "SORTBY";

/// A sort named for the type it compares: `Number.sort(xs)` is the family
/// function `NUMBER.SORT`; by a function key, `Number.sort(xs, f)` is the
/// collection op the tree calls `SORTBY_NUMBER`, whose `compare` is
/// `Number`.
#[derive(Debug)]
pub struct TypedSort {
    /// The plain sort's canonical name (`NUMBER.SORT`).
    pub plain: &'static str,
    /// The tree's name for the sort by a function key (`SORTBY_NUMBER`),
    /// which no program writes.
    pub keyed: &'static str,
    pub compare: SortCompare,
    pub members: MemberType,
}

pub const TYPED_SORTS: &[TypedSort] = &[
    TypedSort { plain: "NUMBER.SORT", keyed: "SORTBY_NUMBER", compare: SortCompare::Number, members: MemberType::Number },
    TypedSort { plain: "TEXT.SORT", keyed: "SORTBY_TEXT", compare: SortCompare::Text, members: MemberType::Text },
    TypedSort { plain: "DATE.SORT", keyed: "SORTBY_DATE", compare: SortCompare::Date, members: MemberType::Date },
    TypedSort { plain: "DATETIME.SORT", keyed: "SORTBY_DATETIME", compare: SortCompare::Datetime, members: MemberType::Datetime },
];

/// Whether `callee` is a sort by a function key as the tree names it, and
/// what it compares: `SORTBY` (`sort`) compares as it always has (`None`);
/// `SORTBY_NUMBER` compares numbers. Exactly as written: the tree's names
/// are never a program's.
pub fn keyed_sort(callee: &str) -> Option<Option<SortCompare>> {
    if callee == SORT_BY {
        return Some(None);
    }
    TYPED_SORTS.iter().find(|s| s.keyed == callee).map(|s| Some(s.compare))
}

/// Whether `name` is a typed sort's canonical name or its function id
/// (`NUMBER.SORT`, `number.sort`): compared with the table, never read
/// from the name's text.
pub fn is_typed_sort(name: &str) -> bool {
    TYPED_SORTS.iter().any(|s| s.plain.eq_ignore_ascii_case(name))
}

/// What every sort's settings are, as a settings mistake says it: the
/// parser's for a sort with no key, the checker's for one by a function.
/// `sort` is the function as the author wrote it (`Number.sort`).
pub fn sort_settings_rule(sort: &str) -> String {
    format!("`{sort}`'s settings are `{{ order: \"asc\" }}` or `{{ order: \"desc\" }}`, written in place")
}

/// The tree's name for the sort by a function key of the sort row
/// `canonical` (`SORT`, `NUMBER.SORT`).
pub fn keyed_callee(canonical: &str) -> &'static str {
    TYPED_SORTS.iter().find(|s| s.plain == canonical).map_or(SORT_BY, |s| s.keyed)
}

/// The typed sort of a list of `members`.
pub fn typed_sort_of(members: MemberType) -> &'static TypedSort {
    TYPED_SORTS.iter().find(|s| s.members == members).expect("a typed sort for each type of member")
}

/// The typed sort that compares `compare`.
pub fn typed_sort(compare: SortCompare) -> &'static TypedSort {
    TYPED_SORTS.iter().find(|s| s.compare == compare).expect("a typed sort for each comparison")
}

/// §2.1 core words and §2.2 namespaces, in the design's order.
pub const SPELLINGS: &[Spelling] = &[
    // Core words: always there, never qualified.
    row("MAP", "map", SettingsLast),
    row("FILTER", "filter", SettingsLast),
    row("REDUCE", "reduce", ReduceOrder),
    row("COUNT", "count", Same),
    row("FIRST", "first", Same),
    row("ONLY", "only", Same),
    row("EXISTS", "exists", ExistsWalk),
    row("COALESCE", "coalesce", Same),
    retired("SORT", "sort", SortKey),
    old_retired(SORT_BY, "sort", SettingsLast),
    // The typed sorts by a function key (`TYPED_SORTS`), as `SORTBY`.
    old("SORTBY_NUMBER", "Number.sort", SettingsLast),
    old("SORTBY_TEXT", "Text.sort", SettingsLast),
    old("SORTBY_DATE", "Date.sort", SettingsLast),
    old("SORTBY_DATETIME", "DateTime.sort", SettingsLast),
    row("MEMBERS", "members", Same),
    removed("AI", "ai", AiTier),
    row("ERROR", "fail", Same),
    row("callback", "callback", CallbackClosure),
    // Text
    row("TRIM", "Text.trim", Same),
    row("LOWER", "Text.lower", Same),
    row("UPPER", "Text.upper", Same),
    row("LENGTH", "Text.length", Same),
    row("SPLIT", "Text.split", Same),
    row("CONCAT", "Text.concat", Same),
    row("JOIN", "Text.join", Same),
    retired("TOSTRING", "Text.from", Same),
    row("CHUNKS", "Text.chunks", Same),
    row("TEXT.REGEX_EXTRACT", "Text.regexExtract", Same),
    row("TEXT.SLUG", "Text.slug", Same),
    row("TEXT.PAIRS", "Text.pairs", Same),
    row("TEXT.SORT", "Text.sort", SortKey),
    new("CONTAINS", "Text.includes", Contains),
    // Text, from Gleam's `string`: counted and cut by grapheme
    row("TEXT.STARTS_WITH", "Text.startsWith", Same),
    row("TEXT.ENDS_WITH", "Text.endsWith", Same),
    row("TEXT.REPLACE_ALL", "Text.replaceAll", Same),
    row("TEXT.TRIM_START", "Text.trimStart", Same),
    row("TEXT.TRIM_END", "Text.trimEnd", Same),
    row("TEXT.REMOVE_PREFIX", "Text.removePrefix", Same),
    row("TEXT.REMOVE_SUFFIX", "Text.removeSuffix", Same),
    row("TEXT.CROP", "Text.crop", Same),
    row("TEXT.SPLIT_ONCE", "Text.splitOnce", Same),
    row("TEXT.REPEAT", "Text.repeat", Same),
    row("TEXT.CAPITALISE", "Text.capitalise", Same),
    row("TEXT.FIRST", "Text.first", Same),
    row("TEXT.LAST", "Text.last", Same),
    row("TEXT.SLICE", "Text.slice", Same),
    row("TEXT.DROP_START", "Text.dropStart", Same),
    row("TEXT.DROP_END", "Text.dropEnd", Same),
    row("TEXT.PAD_START", "Text.padStart", Same),
    row("TEXT.PAD_END", "Text.padEnd", Same),
    row("TEXT.REVERSE", "Text.reverse", Same),
    row("TEXT.POP_GRAPHEME", "Text.popGrapheme", Same),
    row("TEXT.TO_GRAPHEMES", "Text.toGraphemes", Same),
    row("TEXT.TO_CODE_POINTS", "Text.toCodePoints", Same),
    row("TEXT.FROM_CODE_POINT", "Text.fromCodePoint", Same),
    // Json
    row("TEXT.SERIALISE", "Json.stringify", JsonStringify),
    // Number
    row("ABS", "Number.abs", Same),
    row("ROUND", "Number.round", Same),
    row("FLOOR", "Number.floor", Same),
    row("CEIL", "Number.ceil", Same),
    row("NUMBER", "Number.parse", Same),
    old_asked("TONUMBER", "Number.parse", Same, "read an absent value as 0, and the text \"Infinity\" as an infinity, where `Number.parse` answers absent for both"),
    row("NUMBER.FORMAT", "Number.format", Same),
    row("NUMBER.SUM", "Number.sum", Same),
    row("NUMBER.AVERAGE", "Number.average", Same),
    row("NUMBER.SMALLEST", "Number.smallest", Same),
    row("NUMBER.LARGEST", "Number.largest", Same),
    row("NUMBER.TO_PRECISION", "Number.toPrecision", Same),
    row("NUMBER.SORT", "Number.sort", SortKey),
    row("NUMBER.TO_TEXT", "Number.toText", Same),
    // Number, from Gleam's `int` and `float`
    row("NUMBER.POW", "Number.pow", Same),
    row("NUMBER.MAX", "Number.max", Same),
    row("NUMBER.MIN", "Number.min", Same),
    row("NUMBER.MODULO", "Number.modulo", Same),
    row("NUMBER.TRUNC", "Number.trunc", Same),
    row("NUMBER.SQRT", "Number.sqrt", Same),
    row("NUMBER.EXP", "Number.exp", Same),
    row("NUMBER.LOG", "Number.log", Same),
    row("NUMBER.PRODUCT", "Number.product", Same),
    row("NUMBER.LOOSELY_EQUALS", "Number.looselyEquals", Same),
    row("NUMBER.TO_BASE_TEXT", "Number.toBaseText", Same),
    row("NUMBER.BASE_PARSE", "Number.baseParse", Same),
    row("NUMBER.BITWISE_AND", "Number.bitwiseAnd", Same),
    row("NUMBER.BITWISE_OR", "Number.bitwiseOr", Same),
    row("NUMBER.BITWISE_EXCLUSIVE_OR", "Number.bitwiseExclusiveOr", Same),
    row("NUMBER.BITWISE_NOT", "Number.bitwiseNot", Same),
    row("NUMBER.BITWISE_SHIFT_LEFT", "Number.bitwiseShiftLeft", Same),
    row("NUMBER.BITWISE_SHIFT_RIGHT", "Number.bitwiseShiftRight", Same),
    row("NUMBER.RANDOM", "Number.random", Same),
    // A collection op: its function runs once per whole number.
    row("RANGE", "Number.range", SecondBeforeFunction),
    // Boolean
    row("BOOLEAN.TO_TEXT", "Boolean.toText", Same),
    // Date, DateTime
    retired("DATE", "Date.from", Same),
    row("DATE.PARSE", "Date.parse", Same),
    row("DATE.ADD_DAYS", "Date.addDays", Same),
    row("DATE.DAYS_BETWEEN", "Date.daysBetween", Same),
    row("DATE.FORMAT", "Date.format", Same),
    row("DATE.TODAY", "Date.today", Same),
    row("DATE.EARLIEST", "Date.earliest", Same),
    row("DATE.LATEST", "Date.latest", Same),
    row("DATE.SORT", "Date.sort", SortKey),
    retired("DATETIME", "DateTime.from", Same),
    row("DATETIME.AT", "DateTime.at", Same),
    row("DATETIME.EARLIEST", "DateTime.earliest", Same),
    row("DATETIME.LATEST", "DateTime.latest", Same),
    row("DATETIME.SORT", "DateTime.sort", SortKey),
    row("DATE.FORMAT_ISO", "DateTime.toIso", Same),
    row("DATETIME.PARSE", "DateTime.parse", Same),
    row("DATETIME.TO_DATE", "DateTime.toDate", Same),
    row("DATETIME.FORMAT", "DateTime.format", Same),
    // Currency, Url
    row("CURRENCY.GET_NUMBER_FROM_FIGURE", "Currency.numberFromFigure", Same),
    row("CURRENCY.GET_CODE_FROM_FIGURE", "Currency.codeFromFigure", Same),
    row("CURRENCY.FORMAT_FIGURE", "Currency.formatFigure", Same),
    row("URL.HOST", "Url.host", Same),
    // Url, from Gleam's `uri`
    row("URL.PARSE", "Url.parse", Same),
    row("URL.TO_TEXT", "Url.toText", Same),
    row("URL.ORIGIN", "Url.origin", Same),
    row("URL.MERGE", "Url.merge", Same),
    row("URL.PATH_SEGMENTS", "Url.pathSegments", Same),
    row("URL.PARSE_QUERY", "Url.parseQuery", Same),
    row("URL.QUERY_TO_TEXT", "Url.queryToText", Same),
    row("URL.PERCENT_ENCODE", "Url.percentEncode", Same),
    row("URL.PERCENT_DECODE", "Url.percentDecode", Same),
    // List
    retired("SUM", "List.sum", Same),
    retired("AVG", "List.avg", Same),
    retired("MIN", "List.min", Same),
    retired("MAX", "List.max", Same),
    row("LAST", "List.last", Same),
    row("COLLECT", "List.from", Same),
    row("MULTI", "List.compact", Same),
    row("GROUPBY", "List.groupBy", Same),
    row("KEYBY", "List.keyBy", Same),
    new("IN", "List.includes", ListIncludes),
    row("LIST.DISTINCT", "List.distinct", Same),
    // List, from Gleam's `list`: the functions that never look inside a member
    row("LIST.TAKE", "List.take", Same),
    row("LIST.DROP", "List.drop", Same),
    row("LIST.REST", "List.rest", Same),
    row("LIST.REVERSE", "List.reverse", Same),
    row("LIST.SPLIT", "List.split", Same),
    row("LIST.ZIP", "List.zip", Same),
    row("LIST.STRICT_ZIP", "List.strictZip", Same),
    row("LIST.UNZIP", "List.unzip", Same),
    row("LIST.TRANSPOSE", "List.transpose", Same),
    row("LIST.INTERLEAVE", "List.interleave", Same),
    row("LIST.INTERSPERSE", "List.intersperse", Same),
    row("LIST.WINDOW", "List.window", Same),
    row("LIST.WINDOW_BY2", "List.windowBy2", Same),
    row("LIST.SIZED_CHUNK", "List.sizedChunk", Same),
    row("LIST.REPEAT", "List.repeat", Same),
    row("LIST.COMBINATIONS", "List.combinations", Same),
    row("LIST.COMBINATION_PAIRS", "List.combinationPairs", Same),
    row("LIST.PERMUTATIONS", "List.permutations", Same),
    row("LIST.FLAT", "List.flat", Same),
    row("LIST.KEY_FIND", "List.keyFind", Same),
    row("LIST.KEY_FILTER", "List.keyFilter", Same),
    row("LIST.KEY_POP", "List.keyPop", Same),
    row("LIST.KEY_SET", "List.keySet", Same),
    row("LIST.SHUFFLE", "List.shuffle", Same),
    row("LIST.SAMPLE", "List.sample", Same),
    // List, from Gleam's `list`: the collection ops that take a function
    row("INDEXMAP", "List.indexMap", SettingsLast),
    row("INDEXFOLD", "List.indexFold", ReduceOrder),
    row("MAP2", "List.map2", SecondBeforeFunction),
    row("MAPFOLD", "List.mapFold", ReduceOrder),
    row("REDUCERIGHT", "List.reduceRight", ReduceOrder),
    row("FOLDUNTIL", "List.foldUntil", ReduceOrder),
    row("SCAN", "List.scan", ReduceOrder),
    row("TAKEWHILE", "List.takeWhile", Same),
    row("DROPWHILE", "List.dropWhile", Same),
    row("SPLITWHILE", "List.splitWhile", Same),
    row("CHUNK", "List.chunk", Same),
    row("FLATMAP", "List.flatMap", SettingsLast),
    // Dict
    row("DICT.KEYS", "Dict.keys", Same),
    row("DICT.VALUES", "Dict.values", Same),
    row("DICT.ENTRIES", "Dict.entries", Same),
    // File
    row("FILE", "File.from", Same),
    row("READ", "File.read", Same),
    // Not calls.
    old("ISNULL", "== null", NullTest),
    old("AT", "[]", Index),
];

/// The core words (§2.1): always there, never qualified. `race`, `all`,
/// `callback`, `extract` and `extractOne` are read by the grammar, `sleep`
/// and `until` after `await`; the rest are functions the spelling rewrite
/// reads.
pub const CORE_WORDS: &[&str] = &[
    "map", "filter", "reduce", "count", "first", "only", "exists", "coalesce", "sort", "sleep", "until", "race", "all", "callback", "ai",
    "extract", "extractOne", "members", "fail",
];

/// What a name a program binds hides (§4.2): a core word or a standard
/// namespace, exactly as written, or a word of the expression grammar, in any
/// letter case. Letter case counts for the first two: `upper` hides nothing
/// (`Text.upper` is the function), nor does `Map`.
pub fn hidden_by(name: &str) -> Option<String> {
    if CORE_WORDS.contains(&name) {
        Some(format!("the core word `{name}`"))
    } else if NAMESPACES.contains(&name) {
        Some(format!("the namespace `{name}`"))
    } else {
        expression_word(name)
    }
}

/// A word the expression grammar reads as itself in any letter case
/// (`crate::lexer::KEYWORDS`), so a name spelled so is never read back: `true
/// = 5` would leave every later `true` the literal. TypeScript refuses `true`
/// as an identifier for the same reason.
fn expression_word(name: &str) -> Option<String> {
    let upper = name.to_ascii_uppercase();
    let keyword = crate::lexer::KEYWORDS.iter().find(|k| **k == upper)?;
    let word = keyword.to_lowercase();
    Some(match *keyword {
        "TRUE" | "FALSE" | "NULL" => format!("the literal `{word}`"),
        _ => format!("the expression word `{word}`"),
    })
}

/// The words of the expression grammar, as a name would spell them.
pub fn expression_words() -> impl Iterator<Item = String> {
    crate::lexer::KEYWORDS.iter().map(|k| k.to_lowercase())
}

/// The standard namespaces (§2.2): values that hold functions.
pub const NAMESPACES: &[&str] = &["Text", "Number", "Date", "DateTime", "Boolean", "Currency", "Url", "Json", "List", "Dict", "File"];

// ── Wrong spellings ─────────────────────────────────────────────────────────
//
// What a message names when a program spells a built-in as another language
// does (plans/next-release-2026-12-26/BUILTINS-PLAN.md §4). A built-in
// written in another letter case, with underscores, or under another
// namespace is found from `SPELLINGS` itself; the rest are the tables below.
// A batch of built-ins adds its rows here and nowhere else.

/// A built-in a message offers by what it does: "raise a number to a power
/// with `Number.pow(base, exponent)`". `also` is a second built-in the
/// same words may mean, offered after it.
#[derive(Debug)]
pub struct Offered {
    pub current: &'static str,
    pub does: &'static str,
    pub also: Option<&'static str>,
}

const fn offered(current: &'static str, does: &'static str) -> Offered {
    Offered { current, does, also: None }
}

pub const OFFERED: &[Offered] = &[
    offered("Number.pow", "raise a number to a power"),
    offered("Number.sqrt", "take a number's square root"),
    offered("Number.exp", "raise e to a power"),
    offered("Number.log", "take a number's natural logarithm"),
    offered("Number.trunc", "drop a number's fraction"),
    offered("Number.modulo", "take a remainder with the divisor's sign"),
    // The owner's ruling (2026-12-26): each form names the other.
    Offered { current: "Number.max", does: "take the larger of two numbers", also: Some("the largest of a list with `Number.largest(list)`") },
    Offered { current: "Number.min", does: "take the smaller of two numbers", also: Some("the smallest of a list with `Number.smallest(list)`") },
    offered("Number.bitwiseAnd", "keep the bits two whole numbers share"),
    offered("Number.bitwiseOr", "keep the bits either of two whole numbers has"),
    offered("Number.bitwiseExclusiveOr", "keep the bits only one of two whole numbers has"),
    offered("Number.bitwiseNot", "flip the bits of a whole number"),
    offered("Number.bitwiseShiftLeft", "shift the bits of a whole number left"),
    offered("Number.bitwiseShiftRight", "shift the bits of a whole number right"),
    offered("List.distinct", "keep each value of a list once"),
    offered("List.take", "keep the first members of a list"),
    offered("List.drop", "leave out the first members of a list"),
    offered("List.rest", "drop the first member of a list"),
    offered("List.reverse", "turn a list around"),
    offered("List.window", "slide a window over a list"),
    offered("List.windowBy2", "pair each member of a list with the next"),
    offered("List.sizedChunk", "cut a list into pieces of a size"),
    offered("List.intersperse", "put a value between the members of a list"),
    offered("List.repeat", "build a list of one value repeated"),
    offered("List.flat", "join the lists of a list into one"),
    offered("List.indexMap", "run a function on each member of a list and its position"),
    offered("List.indexFold", "fold a list into one value, handing the function each member's position"),
    offered("List.map2", "run a function on the members of two lists, pair by pair"),
    offered("List.mapFold", "carry a value through a list while mapping each member"),
    offered("List.reduceRight", "fold a list into one value from its last member"),
    offered("List.foldUntil", "fold a list until the function says it is done"),
    offered("List.scan", "list every value a fold carries"),
    offered("List.takeWhile", "keep the first members of a list while a test passes"),
    offered("List.dropWhile", "leave out the first members of a list while a test passes"),
    offered("List.splitWhile", "cut a list at the first member a test fails"),
    offered("List.chunk", "cut a list into runs of members with the same key"),
    offered("List.flatMap", "run a function on each member of a list and join the lists it answers"),
    offered("Number.range", "fold over the whole numbers from one number up to another"),
    offered("Text.startsWith", "test whether a text starts with another"),
    offered("Text.endsWith", "test whether a text ends with another"),
    offered("Text.replaceAll", "replace every match in a text"),
    offered("Text.trimStart", "remove the whitespace at the start of a text"),
    offered("Text.trimEnd", "remove the whitespace at the end of a text"),
    offered("Text.capitalise", "upper case the first character of a text and lower case the rest"),
    Offered {
        current: "Text.first",
        does: "take the first character of a text",
        also: Some("the last with `Text.last(text)`, or a list's member at a place with `xs[i]`"),
    },
    offered("Text.slice", "take the part of a text from a start up to, not including, an end"),
    offered("Text.padStart", "pad the start of a text to a length"),
    offered("Text.padEnd", "pad the end of a text to a length"),
    offered("Text.reverse", "turn a text around"),
    offered("Text.toGraphemes", "list the characters of a text"),
    offered("Text.toCodePoints", "list the code points of a text"),
    offered("Text.fromCodePoint", "make a text from its code points"),
    offered("Url.parse", "read a URL into its parts"),
    offered("Url.toText", "write a URL's parts as text"),
    offered("Url.origin", "take the origin of a URL"),
    offered("Url.merge", "resolve a relative URL against a base"),
    offered("Url.pathSegments", "list the segments of a URL's path"),
    offered("Url.parseQuery", "read a query into its keys and values"),
    offered("Url.queryToText", "write key and value pairs as a query"),
    offered("Url.percentEncode", "percent encode a text"),
    offered("Url.percentDecode", "percent decode a text"),
    offered("Number.random", "draw a whole number at random"),
    offered("List.shuffle", "put a list's members in a random order"),
    offered("List.sample", "pick members of a list at random"),
];

/// A word another language writes for a built-in, matched in any letter
/// case, and the built-in (`OFFERED`) it means. A word written twice means
/// a built-in of each namespace: under one, its own; bare, the first.
pub const OTHER_WORDS: &[(&str, &str)] = &[
    ("pow", "Number.pow"),
    ("power", "Number.pow"),
    ("sqrt", "Number.sqrt"),
    ("squareRoot", "Number.sqrt"),
    ("square_root", "Number.sqrt"),
    ("exp", "Number.exp"),
    ("exponential", "Number.exp"),
    ("log", "Number.log"),
    ("ln", "Number.log"),
    ("logarithm", "Number.log"),
    ("trunc", "Number.trunc"),
    ("truncate", "Number.trunc"),
    ("mod", "Number.modulo"),
    ("max", "Number.max"),
    ("min", "Number.min"),
    ("xor", "Number.bitwiseExclusiveOr"),
    ("uniq", "List.distinct"),
    ("unique", "List.distinct"),
    ("limit", "List.take"),
    ("islice", "List.take"),
    ("skip", "List.drop"),
    ("tail", "List.rest"),
    ("reversed", "List.reverse"),
    ("sliding", "List.window"),
    ("windowed", "List.window"),
    ("pairwise", "List.windowBy2"),
    ("chunked", "List.sizedChunk"),
    ("batched", "List.sizedChunk"),
    ("interpose", "List.intersperse"),
    ("replicate", "List.repeat"),
    ("flat", "List.flat"),
    ("flatten", "List.flat"),
    ("enumerate", "List.indexMap"),
    ("mapIndexed", "List.indexMap"),
    ("foldRight", "List.reduceRight"),
    ("fold_right", "List.reduceRight"),
    ("foldr", "List.reduceRight"),
    ("foldWhile", "List.foldUntil"),
    ("accumulate", "List.scan"),
    ("zipWith", "List.map2"),
    ("concatMap", "List.flatMap"),
    ("span", "List.splitWhile"),
    ("partitionBy", "List.chunk"),
    ("hasPrefix", "Text.startsWith"),
    ("hasSuffix", "Text.endsWith"),
    ("replace", "Text.replaceAll"),
    ("lstrip", "Text.trimStart"),
    ("ltrim", "Text.trimStart"),
    ("trimLeft", "Text.trimStart"),
    ("rstrip", "Text.trimEnd"),
    ("rtrim", "Text.trimEnd"),
    ("trimRight", "Text.trimEnd"),
    ("capitalize", "Text.capitalise"),
    ("ucfirst", "Text.capitalise"),
    ("charAt", "Text.first"),
    ("at", "Text.first"),
    ("substring", "Text.slice"),
    ("substr", "Text.slice"),
    ("padLeft", "Text.padStart"),
    ("rjust", "Text.padStart"),
    ("padRight", "Text.padEnd"),
    ("ljust", "Text.padEnd"),
    ("reversed", "Text.reverse"),
    ("graphemes", "Text.toGraphemes"),
    ("to_utf_codepoints", "Text.toCodePoints"),
    ("fromCodepoints", "Text.fromCodePoint"),
    ("fromCodePoints", "Text.fromCodePoint"),
    ("from_utf_codepoints", "Text.fromCodePoint"),
    ("encodeURIComponent", "Url.percentEncode"),
    ("decodeURIComponent", "Url.percentDecode"),
    ("urlparse", "Url.parse"),
    ("urljoin", "Url.merge"),
    ("urlencode", "Url.queryToText"),
    ("random", "Number.random"),
    ("random", "List.sample"),
    ("rand", "Number.random"),
    ("randint", "Number.random"),
    ("randrange", "Number.random"),
    ("randomInt", "Number.random"),
    ("choice", "List.sample"),
];

/// A word whose arguments mean something other than the built-in's it
/// names: JavaScript's `substr` takes a length where `Text.slice` takes an
/// end, Python's `randint` a lowest and a highest it may draw where
/// `Number.random` takes a most it never draws, and `choice` one member where
/// `List.sample` takes a count. The message names the built-in, and no edit
/// renames the call.
pub const OTHER_WORDS_OTHER_ARGUMENTS: &[&str] = &["substr", "randint", "choice"];

/// A namespace of another language (Gleam's modules, JavaScript's `Math`),
/// matched in any letter case, and the namespace it means.
pub const OTHER_NAMESPACES: &[(&str, &str)] =
    &[("string", "Text"), ("int", "Number"), ("float", "Number"), ("bool", "Boolean"), ("list", "List"), ("uri", "Url"), ("math", "Number"), ("random", "Number")];

/// An operator the language does not have, and the built-in (`OFFERED`)
/// that does its job.
pub const OTHER_OPERATORS: &[(&str, &str)] = &[
    ("**", "Number.pow"),
    ("^", "Number.pow"),
    ("&", "Number.bitwiseAnd"),
    ("|", "Number.bitwiseOr"),
    ("~", "Number.bitwiseNot"),
    ("<<", "Number.bitwiseShiftLeft"),
    (">>", "Number.bitwiseShiftRight"),
];

/// A call of one form given the other form's arguments, by the lowered id
/// and the number of arguments: what the message adds.
pub const OTHER_FORMS: &[(&str, usize, &str)] = &[
    ("number.max", 1, "the largest of a list is `Number.largest(list)`"),
    ("number.min", 1, "the smallest of a list is `Number.smallest(list)`"),
    ("number.largest", 2, "the larger of two numbers is `Number.max(a, b)`"),
    ("number.smallest", 2, "the smaller of two numbers is `Number.min(a, b)`"),
    ("number.random", 0, "it draws from 0 up to, not including, `max`, and a fraction is `Number.random(1000000) / 1000000`"),
];

/// What a call of the family function `id` with `given` arguments means instead.
pub fn other_form(id: &str, given: usize) -> Option<&'static str> {
    OTHER_FORMS.iter().find(|(of, count, _)| *of == id && *count == given).map(|(_, _, says)| *says)
}

/// The built-in a wrong spelling means.
#[derive(Debug, Clone, Copy)]
pub struct Meant {
    pub current: &'static str,
    offered: Option<&'static Offered>,
    /// Whether the arguments written mean what the built-in's do.
    same_arguments: bool,
}

impl Meant {
    /// A built-in meant by another language's word for it: offered by what it does.
    fn of(current: &'static str) -> Meant {
        Meant { current, offered: OFFERED.iter().find(|o| o.current == current), same_arguments: true }
    }

    /// The call as its signature writes it (`Number.pow(base, exponent)`),
    /// or the name alone where the vocabulary holds no signature for it.
    pub fn signature(&self) -> String {
        match family_function(self.current) {
            Some(f) => format!("{}{}", self.current, f.signature.find('(').map_or("", |at| &f.signature[at..])),
            None => self.current.to_string(),
        }
    }

    /// What a message says after a dash: "raise a number to a power with
    /// `Number.pow(base, exponent)`", or "did you mean `Number.sqrt`?"
    /// for the same name written another way.
    pub fn hint(&self) -> String {
        match self.offered {
            Some(o) => format!("{} with `{}`{}", o.does, self.signature(), o.also.map_or(String::new(), |also| format!(", or {also}"))),
            // A name that differs only in its spelling keeps the hint 0.18.2 gave.
            None => format!("did you mean `{}`?", self.current),
        }
    }

    /// Whether a call of `given` arguments carries over to it one to one, so
    /// a fix may rename the callee alone.
    pub fn takes(&self, given: usize) -> bool {
        self.same_arguments && family_function(self.current).is_none_or(|f| (f.arity.min..=f.arity.max).contains(&given))
    }
}

/// What a standard namespace has, as its members are written: each one the
/// language reads, once, in the order the table lists them.
pub fn members_of(namespace: &str) -> Vec<&'static str> {
    let mut members: Vec<&'static str> = SPELLINGS
        .iter()
        .filter(|s| !s.old_only && !s.retired)
        .filter_map(|s| s.current.split_once('.').filter(|(ns, _)| *ns == namespace).map(|(_, member)| member))
        .collect();
    let mut seen = std::collections::BTreeSet::new();
    members.retain(|member| seen.insert(*member));
    members
}

fn family_function(current: &str) -> Option<&'static crate::lowering::vocabulary::FamilyFunction> {
    let id = by_current(current)?.canonical.to_ascii_lowercase();
    crate::lowering::vocabulary::vocabulary().families.iter().flat_map(|f| f.functions.iter()).find(|f| f.id == id)
}

/// A name with letter case and underscores set aside, and Gleam's `string`
/// read as `text` (§1.1: `to_base_string` is `toBaseText`).
fn plain(name: &str) -> String {
    name.chars().filter(|c| *c != '_').flat_map(char::to_lowercase).collect::<String>().replace("string", "text")
}

/// Every namespace's built-in whose member is `member` exactly
/// (`Text.reverse`, `List.reverse` for `reverse`), in the table's order.
pub fn holding(member: &str) -> Vec<&'static str> {
    let mut found: Vec<&'static str> = SPELLINGS
        .iter()
        .filter(|s| !s.old_only && !s.retired)
        .filter(|s| s.current.split_once('.').is_some_and(|(_, m)| m == member))
        .map(|s| s.current)
        .collect();
    let mut seen = std::collections::BTreeSet::new();
    found.retain(|current| seen.insert(*current));
    found
}

/// What a message says of a member two namespaces hold, where nothing tells
/// which was meant: each is named and none chosen.
pub fn in_several_places(forms: &[&str]) -> String {
    let member = forms.first().and_then(|form| form.rsplit('.').next()).unwrap_or_default();
    let named: Vec<String> = forms.iter().map(|form| format!("`{form}`")).collect();
    format!("'{member}' is in more than one place, {}: write the one that takes this value", named.join(" and "))
}

/// The one built-in of `namespace` (of any, where `None`) whose member is
/// `member` written plainly: none where two namespaces hold it (`sort`).
fn same_name(member: &str, namespace: Option<&str>) -> Option<Meant> {
    let member = plain(member);
    let mut found = SPELLINGS
        .iter()
        .filter(|s| !s.old_only && !s.retired)
        .filter(|s| s.current.split_once('.').is_some_and(|(ns, m)| plain(m) == member && namespace.is_none_or(|n| n == ns)))
        .map(|s| s.current);
    let first = found.next()?;
    found.all(|other| other == first).then_some(Meant { current: first, offered: None, same_arguments: true })
}

/// Another language's word for a built-in: the one of `namespace` where a
/// row names one there, else the first row's.
fn other_word(word: &str, namespace: Option<&str>) -> Option<Meant> {
    let mut rows = OTHER_WORDS.iter().filter(|(w, _)| w.eq_ignore_ascii_case(word)).map(|(_, current)| *current).peekable();
    let first = *rows.peek()?;
    let current = rows.find(|current| namespace.is_some_and(|n| current.split_once('.').is_some_and(|(ns, _)| ns == n))).unwrap_or(first);
    let same_arguments = !OTHER_WORDS_OTHER_ARGUMENTS.iter().any(|w| w.eq_ignore_ascii_case(word));
    Some(Meant { same_arguments, ..Meant::of(current) })
}

/// The built-in a call written `written` means where it names none
/// (`Number.pow`, `Math.max`, `float.square_root`, `pow`): the same name in
/// the namespace written, then another language's word for it, then the
/// same name in another namespace. Under another language's namespace its
/// word comes first: `Math.max` means what JavaScript's does.
pub fn meant(written: &str) -> Option<Meant> {
    let Some((namespace, member)) = written.rsplit_once('.') else {
        return other_word(written, None).or_else(|| same_name(written, None));
    };
    if let Some(own) = NAMESPACES.iter().find(|n| n.eq_ignore_ascii_case(namespace)) {
        return same_name(member, Some(own)).or_else(|| other_word(member, Some(own))).or_else(|| same_name(member, None));
    }
    let (_, means) = OTHER_NAMESPACES.iter().find(|(other, _)| other.eq_ignore_ascii_case(namespace))?;
    other_word(member, Some(means)).or_else(|| same_name(member, Some(means))).or_else(|| same_name(member, None))
}

/// The built-in that does the job of an operator the language does not have.
pub fn meant_by_operator(written: &str) -> Option<Meant> {
    OTHER_OPERATORS.iter().find(|(operator, _)| *operator == written).map(|(_, current)| Meant::of(current))
}

/// The CAPS walk words 0.14 read inside walk brackets (§4.1): each the member
/// name of one everyday function, upper-cased, namespace dropped, in any
/// letter case. From 0.15 the brackets take the everyday spelling and refuse
/// these by name; each still names the tree the everyday spelling reads into.
pub const WALK_CAPS: &[(&str, &str)] = &[
    ("LOWER", "Text.lower"),
    ("UPPER", "Text.upper"),
    ("TRIM", "Text.trim"),
    ("LENGTH", "Text.length"),
    ("ABS", "Number.abs"),
    ("ROUND", "Number.round"),
    ("FLOOR", "Number.floor"),
    ("CEIL", "Number.ceil"),
    ("DATE", "Date.from"),
    ("DATETIME", "DateTime.from"),
    ("NUMBER", "Number.parse"),
    ("COALESCE", "coalesce"),
    ("EXISTS", "exists"),
];

/// Words spelled differently outside walk brackets (§2.3).
pub const OPERATORS: &[(&str, &str)] =
    &[("AND", "&&"), ("OR", "||"), ("NOT", "!"), ("TRUE", "true"), ("FALSE", "false"), ("NULL", "null"), ("IS", "is")];

/// Statement words retired or respelled (§2.11, §2.12).
pub const STATEMENT_WORDS: &[(&str, &str)] = &[("movement", "function")];

/// A plugin's name (§2.10): its registry name in camelCase,
/// one spelling, matched exactly. The registry writes `fetch-url`; the catalog
/// keys it `fetch_url` (the name the older language imports); the current language imports
/// `fetchUrl`. Either key reads here.
pub fn plugin_name(registry: &str) -> String {
    let mut out = String::with_capacity(registry.len());
    let mut upper = false;
    for c in registry.chars() {
        if c == '-' || c == '_' {
            upper = !out.is_empty();
        } else if upper {
            out.push(c.to_ascii_uppercase());
            upper = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// The catalog's key of the plugin the current language imports as `written`
/// (`fetchUrl` → `fetch_url`): the key whose `plugin_name` is exactly
/// `written`. None when no key spells that way (`fetch_url`, `FetchUrl`).
pub fn plugin_key(written: &str) -> Option<String> {
    let mut key = String::with_capacity(written.len() + 4);
    for c in written.chars() {
        if c.is_ascii_uppercase() {
            key.push('_');
            key.push(c.to_ascii_lowercase());
        } else {
            key.push(c);
        }
    }
    let starts_lower = written.chars().next().is_some_and(|c| c.is_ascii_lowercase());
    (starts_lower && written.chars().all(|c| c.is_ascii_alphanumeric()) && plugin_name(&key) == written).then_some(key)
}

/// The row a current spelling (`Text.upper`, `map`) reads as, exactly as written.
pub fn by_current(written: &str) -> Option<&'static Spelling> {
    SPELLINGS.iter().find(|s| !s.old_only && s.current == written)
}

/// The row of a built-in as the tree names it, in any letter case (the older
/// language read built-in names case-insensitively).
pub fn by_canonical(name: &str) -> Option<&'static Spelling> {
    SPELLINGS.iter().find(|s| !s.new_only && s.canonical.eq_ignore_ascii_case(name))
}

/// The name a diagnostic gives the built-in the tree calls `canonical`:
/// `Text.upper` for `UPPER`. A name the table does not hold is its own
/// spelling.
pub fn spell(canonical: &str) -> String {
    if let Some(s) = by_canonical(canonical)
        && !s.old_only
    {
        return s.current.to_string();
    }
    canonical.to_string()
}

/// The name a program writes for the built-in the tree calls `canonical`,
/// retired or not (`Text.from` for `TOSTRING`): what a message about a call
/// as written names it.
pub fn written(canonical: &str) -> String {
    by_canonical(canonical).map_or_else(|| canonical.to_string(), |s| s.current.to_string())
}

/// What a message calls a declaration, in the canonical wording and where it
/// is declared `function`: the wording a sentence needs first, then the
/// plain noun.
const DECLARATION_PHRASES: &[(&str, &str)] = &[
    ("a movement or function declared or imported here", "a function declared or imported here"),
    ("only movements are called", "only functions are called"),
    ("A movement, a traversal-headed block", "A function, a traversal-headed block"),
    ("its movement with", "its function with"),
];

/// "movement" where it names a program, a file or the engine — the
/// product — not the declared thing: kept as it is.
const PRODUCT_AFTER: &[&str] = &[" run", " file", " engine", " librar"];

/// A message's "a movement" (the declared thing) as "a function".
fn spell_declarations(message: &str) -> String {
    let mut out = message.to_string();
    for (old, new) in DECLARATION_PHRASES {
        out = out.replace(old, new);
    }
    let mut spelled = String::with_capacity(out.len());
    let mut rest = out.as_str();
    while let Some(at) = rest.find("a movement") {
        let after = &rest[at + "a movement".len()..];
        let word_before = rest[..at].chars().last().is_some_and(|c| c.is_alphanumeric() || c == '_');
        let word_after = after.chars().next().is_some_and(|c| c.is_alphanumeric() || c == '_');
        spelled.push_str(&rest[..at]);
        if word_before || word_after || PRODUCT_AFTER.iter().any(|p| after.starts_with(p)) {
            spelled.push_str("a movement");
        } else {
            spelled.push_str("a function");
        }
        rest = after;
    }
    spelled.push_str(rest);
    spelled
}

/// Rewrites every built-in a message names (`UPPER`, `UPPER(text)`,
/// `DATE.TODAY`: a word in capitals the table holds) into the current spelling,
/// and calls a declaration a function: the one place both
/// checkers route a message through, so a message's wording never carries
/// its own copy of a spelling.
pub fn spell_message(message: &str) -> String {
    let message = &spell_declarations(message);
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut out = String::with_capacity(message.len());
    let mut chars = message.char_indices().peekable();
    let mut previous: Option<char> = None;
    // Inside walk brackets (`-[c:Companies WHERE c.Name AND …]->`) the
    // logic words keep their CAPS; a built-in is spelled as outside them
    // (0.15; 0.14 kept its CAPS walk word there).
    let mut walk_depth = 0usize;
    while let Some((i, c)) = chars.next() {
        let next = chars.peek().map(|&(_, d)| d);
        if c == '-' && next == Some('[') {
            walk_depth += 1;
        } else if c == ']' && walk_depth > 0 && next == Some('-') {
            walk_depth -= 1;
        }
        let starts_word = c.is_ascii_uppercase() && !previous.is_some_and(|p| is_word(p) || p == '.');
        if !starts_word {
            out.push(c);
            previous = Some(c);
            continue;
        }
        let mut end = i + c.len_utf8();
        while let Some(&(j, d)) = chars.peek() {
            if d.is_ascii_uppercase() || d.is_ascii_digit() || d == '_' || d == '.' {
                end = j + d.len_utf8();
                chars.next();
            } else {
                break;
            }
        }
        let next_is_word = chars.peek().is_some_and(|&(_, d)| is_word(d));
        let mut word = &message[i..end];
        let mut trailing = "";
        if let Some(stripped) = word.strip_suffix('.') {
            word = stripped;
            trailing = ".";
        }
        let respelled_here = walk_depth == 0 || WALK_CAPS.iter().any(|(caps, _)| *caps == word);
        match by_canonical(word) {
            // A retired spelling is never offered: a message names what
            // replaces it, in its own canonical word.
            Some(s) if respelled_here && !next_is_word && s.canonical == word && !s.old_only && !s.new_only && !s.retired => out.push_str(s.current),
            _ => out.push_str(word),
        }
        out.push_str(trailing);
        previous = message[..end].chars().last();
    }
    out
}

/// The table as the TypeScript reads it (`surface_table` across the WASM).
#[derive(Serialize)]
pub struct Table {
    pub spellings: &'static [Spelling],
    pub namespaces: &'static [&'static str],
    #[serde(rename = "coreWords")]
    pub core_words: &'static [&'static str],
    #[serde(rename = "walkCaps")]
    pub walk_caps: &'static [(&'static str, &'static str)],
    pub operators: &'static [(&'static str, &'static str)],
    #[serde(rename = "statementWords")]
    pub statement_words: &'static [(&'static str, &'static str)],
}

pub const TABLE: Table =
    Table { spellings: SPELLINGS, namespaces: NAMESPACES, core_words: CORE_WORDS, walk_caps: WALK_CAPS, operators: OPERATORS, statement_words: STATEMENT_WORDS };

#[cfg(test)]
mod tests {
    use super::*;

    /// A typed sort is known by its row in `TYPED_SORTS`, as its canonical
    /// name or its function id, and each has the rows a program reads it by.
    #[test]
    fn a_typed_sort_is_one_row_of_the_table() {
        for sort in TYPED_SORTS {
            assert!(is_typed_sort(sort.plain) && is_typed_sort(&sort.plain.to_ascii_lowercase()), "{}", sort.plain);
            let row = by_canonical(sort.plain).unwrap_or_else(|| panic!("{} has a spelling", sort.plain));
            assert_eq!((row.shape, row.retired), (SortKey, false), "{}", sort.plain);
            assert_eq!(keyed_callee(sort.plain), sort.keyed);
            assert_eq!(keyed_sort(sort.keyed), Some(Some(sort.compare)));
            let keyed = SPELLINGS.iter().find(|r| r.canonical == sort.keyed).unwrap_or_else(|| panic!("{} is refused by name", sort.keyed));
            assert_eq!(keyed.current, row.current);
        }
        for other in ["SORT", "sort", "SORTBY", "SORTBY_NUMBER", "NUMBER.SUM", "number.sum", "LIST.DISTINCT"] {
            assert!(!is_typed_sort(other), "{other}");
        }
    }

    #[test]
    fn every_walk_word_is_its_everyday_member_upper_cased() {
        for (caps, everyday) in WALK_CAPS {
            // `DATE` is `Date.from`, `NUMBER` is `Number.parse`: a
            // conversion's walk word is its namespace (design §4.1's list
            // departs from its own member rule there).
            let member = everyday.rsplit('.').next().unwrap();
            let namespace = everyday.split('.').next().unwrap();
            assert!(member.to_ascii_uppercase() == *caps || namespace.to_ascii_uppercase() == *caps, "{caps} / {everyday}");
            assert!(by_current(everyday).is_some(), "{everyday} has a row");
        }
    }

    #[test]
    fn no_two_new_spellings_collide() {
        let mut seen = std::collections::HashSet::new();
        for s in SPELLINGS.iter().filter(|s| !s.old_only) {
            assert!(seen.insert(s.current), "{} twice", s.current);
        }
    }

    #[test]
    fn a_plugin_is_named_in_camel_case_one_way_round() {
        assert_eq!(plugin_name("fetch-url"), "fetchUrl");
        assert_eq!(plugin_name("fetch_url"), "fetchUrl");
        assert_eq!(plugin_name("linkedin_enrichment"), "linkedinEnrichment");
        assert_eq!(plugin_name("research"), "research");
        assert_eq!(plugin_name("web_research_v2"), "webResearchV2");
        for key in ["fetch_url", "linkedin_enrichment", "research", "web_research_v2", "vc_url_retrieval"] {
            assert_eq!(plugin_key(&plugin_name(key)).as_deref(), Some(key));
        }
        assert_eq!(plugin_key("fetch_url"), None);
        assert_eq!(plugin_key("FetchUrl"), None);
        assert_eq!(plugin_key("fetch-url"), None);
    }

    #[test]
    fn spelling_is_the_current_one() {
        assert_eq!(spell("UPPER"), "Text.upper");
        assert_eq!(spell("date.today"), "Date.today");
        assert_eq!(spell("my_function"), "my_function");
        assert_eq!(spell_message("`UPPER(x)` expects text; `MAP` too"), "`Text.upper(x)` expects text; `map` too");
        assert_eq!(spell_message("`Name` is not `AT`"), "`Name` is not `AT`");
        assert_eq!(spell_message("UPPER's 'text' takes text — UPPER(text)"), "Text.upper's 'text' takes text — Text.upper(text)");
        assert_eq!(spell_message("DATE.TODAY needs a zone. MAPPED UPPERCASE COUNT."), "Date.today needs a zone. MAPPED UPPERCASE count.");
        assert_eq!(
            spell_message("'go' is a movement, not a credential — a call names a movement or function declared or imported here; only movements are called"),
            "'go' is a function, not a credential — a call names a function declared or imported here; only functions are called"
        );
        let product = "a movement run does not have it; No movement file named \"x\"; the movement engine";
        assert_eq!(spell_message(product), product);
        assert_eq!(
            spell_message("`COUNT(crm-[c:Companies WHERE LOWER(c.Name) == \"x\" AND NOT c.Done]->)` and LOWER"),
            "`count(crm-[c:Companies WHERE Text.lower(c.Name) == \"x\" AND NOT c.Done]->)` and Text.lower"
        );
    }

    #[test]
    fn a_retired_spelling_is_never_offered_in_a_message() {
        for row in SPELLINGS.iter().filter(|s| s.retired) {
            let message = format!("fold it with {}(…) or '{}'", row.canonical, row.canonical);
            assert_eq!(spell_message(&message), message, "{}", row.canonical);
        }
        assert_eq!(spell_message("fold it ('NUMBER.SUM', NUMBER.SMALLEST(…))"), "fold it ('Number.sum', Number.smallest(…))");
    }

    #[test]
    fn every_retired_row_has_its_successors_and_they_are_current() {
        // A removed row has none: the checker refuses its tree by kind.
        for row in SPELLINGS.iter().filter(|s| s.removed) {
            assert!(row.retired && retirement(row.canonical).is_none(), "{}", row.canonical);
        }
        for row in SPELLINGS.iter().filter(|s| s.retired && !s.removed) {
            let retirement = retirement(row.canonical).unwrap_or_else(|| panic!("{} has no successors", row.canonical));
            assert!(!retirement.successors.is_empty(), "{}", row.canonical);
            for s in retirement.successors {
                let functions = match s.now {
                    Now::FunctionOf(outer, inner) => vec![outer, inner],
                    now => now.function().into_iter().collect(),
                };
                for function in functions {
                    let now = by_canonical(function).unwrap_or_else(|| panic!("{function} has no row"));
                    assert!(!now.retired && !now.old_only, "{function}");
                }
            }
        }
        for r in RETIREMENTS {
            assert!(by_canonical(r.canonical).is_some_and(|s| s.retired), "{} is not a retired row", r.canonical);
        }
        let sum = by_canonical("SUM").unwrap();
        assert_eq!(retired_message(sum, "List.sum"), "the retired spelling `List.sum` is replaced by `Number.sum`, which takes a list of numbers");
        let from = by_canonical("TOSTRING").unwrap();
        assert_eq!(
            retired_message(from, "Text.from"),
            "the retired spelling `Text.from` is replaced by the value itself for text, `Number.toText` for a number, `Boolean.toText` for a boolean, `Date.format(…, \"YYYY-MM-DD\")` for a date or `DateTime.toIso` for a date and time"
        );
        assert_eq!(
            retired_message(by_canonical("DATE").unwrap(), "Date.from"),
            "the retired spelling `Date.from` is replaced by the value itself for a date, `DateTime.toDate` for a date and time or `DateTime.toDate(DateTime.parse(…))` for text"
        );
        assert_eq!(
            retired_message(by_canonical("DATETIME").unwrap(), "DateTime.from"),
            "the retired spelling `DateTime.from` is replaced by `DateTime.at(…, \"00:00\", \"UTC\")` for a date, the value itself for a date and time or `DateTime.parse` for text"
        );
    }

    /// One value of each type is written as text one way, which the retired
    /// `Text.from` is rewritten to.
    #[test]
    fn each_type_is_written_as_text_one_way() {
        let written: Vec<String> = [MemberType::Text, MemberType::Number, MemberType::Boolean, MemberType::Date, MemberType::Datetime].into_iter().map(|of| as_text(of).now.over("x")).collect();
        assert_eq!(written, ["x", "Number.toText(x)", "Boolean.toText(x)", "Date.format(x, \"YYYY-MM-DD\")", "DateTime.toIso(x)"]);
        assert_eq!(as_text(MemberType::Datetime).keeps.change().is_some(), true);
    }

    /// `as_text` answers `Text.from`'s own row, found by its name, for every
    /// type: a row that also reads one value (`Date.from`, next) listed
    /// before it is not its answer.
    #[test]
    fn as_text_is_text_from_s_row_wherever_it_is_listed() {
        let from = retirement("TOSTRING").unwrap();
        for of in [MemberType::Text, MemberType::Number, MemberType::Boolean, MemberType::Date, MemberType::Datetime] {
            let (named, answered) = (from.successor(of).unwrap(), as_text(of));
            assert_eq!((named.now, named.keeps), (answered.now, answered.keeps), "{of:?}");
        }
    }
}

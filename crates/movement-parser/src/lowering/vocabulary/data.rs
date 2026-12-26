// Generated from vocabulary.json by generate.rs (`cargo run -p listen-fire-parser
// --features generate --bin gen-vocabulary`). Do not edit: change the JSON,
// regenerate, then rebuild the WASM.

use super::{Arity, ExactlyOne, Family, FamilyFunction, FileContract, OptionSpec, OptionType, OptionsContract, ReadContract, Vocabulary};

pub static VOCABULARY: Vocabulary = Vocabulary {
    ai_tiers: &["quick", "careful", "thorough"],
    file: FileContract { fn_: "file", signature: "FILE(content, \"pdf\" | \"text\")", artifact_types: &["pdf", "text"] },
    read: ReadContract { fn_: "read", signature: "READ(file)" },
    options: &[
        OptionsContract {
            fn_: "chunks",
            signature: "CHUNKS(text, { size | entities, overlap })",
            arity: 2,
            index: 1,
            options: &[
                OptionSpec {
                    key: "size",
                    type_: OptionType::Number,
                    required: false,
                    summary: "the most characters a piece may be",
                    values: None,
                    unavailable: None,
                },
                OptionSpec {
                    key: "entities",
                    type_: OptionType::Number,
                    required: false,
                    summary: "the most records a piece is expected to yield, cutting on whole lines",
                    values: None,
                    unavailable: None,
                },
                OptionSpec {
                    key: "overlap",
                    type_: OptionType::Number,
                    required: false,
                    summary: "how many characters each piece repeats from the one before it (none by default)",
                    values: None,
                    unavailable: None,
                },
                OptionSpec {
                    key: "unit",
                    type_: OptionType::Literal,
                    required: false,
                    summary: "what size counts — \"chars\"",
                    values: Some(&["chars", "tokens"]),
                    unavailable: Some(&[("tokens", "token chunking is not available yet; use unit: \"chars\"")]),
                },
            ],
            exactly_one: &[ExactlyOne { keys: &["size", "entities"], what: "how big a piece is" }],
            // The cross-option rule is code; this names the one call_shape::agree carries.
            agree: Some("chunks"),
        },
    ],
    families: &[
        Family {
            namespace: "CURRENCY",
            functions: &[
                FamilyFunction { name: "GET_NUMBER_FROM_FIGURE", id: "currency.get_number_from_figure", signature: "CURRENCY.GET_NUMBER_FROM_FIGURE(figure)", arity: Arity { min: 1, max: 1 } },
                FamilyFunction { name: "GET_CODE_FROM_FIGURE", id: "currency.get_code_from_figure", signature: "CURRENCY.GET_CODE_FROM_FIGURE(figure)", arity: Arity { min: 1, max: 1 } },
                FamilyFunction { name: "FORMAT_FIGURE", id: "currency.format_figure", signature: "CURRENCY.FORMAT_FIGURE(number, code)", arity: Arity { min: 2, max: 2 } },
            ],
        },
        Family {
            namespace: "DATE",
            functions: &[
                FamilyFunction { name: "PARSE", id: "date.parse", signature: "DATE.PARSE(text)", arity: Arity { min: 1, max: 1 } },
                FamilyFunction { name: "ADD_DAYS", id: "date.add_days", signature: "DATE.ADD_DAYS(date, days)", arity: Arity { min: 2, max: 2 } },
                FamilyFunction { name: "DAYS_BETWEEN", id: "date.days_between", signature: "DATE.DAYS_BETWEEN(from, to)", arity: Arity { min: 2, max: 2 } },
                FamilyFunction { name: "FORMAT", id: "date.format", signature: "DATE.FORMAT(value, pattern)", arity: Arity { min: 2, max: 2 } },
                FamilyFunction { name: "FORMAT_ISO", id: "date.format_iso", signature: "DATE.FORMAT_ISO(value)", arity: Arity { min: 1, max: 1 } },
                FamilyFunction { name: "TODAY", id: "date.today", signature: "DATE.TODAY(zone)", arity: Arity { min: 1, max: 1 } },
                FamilyFunction { name: "EARLIEST", id: "date.earliest", signature: "DATE.EARLIEST(list)", arity: Arity { min: 1, max: 1 } },
                FamilyFunction { name: "LATEST", id: "date.latest", signature: "DATE.LATEST(list)", arity: Arity { min: 1, max: 1 } },
                FamilyFunction { name: "SORT", id: "date.sort", signature: "DATE.SORT(list, order?)", arity: Arity { min: 1, max: 2 } },
            ],
        },
        Family {
            namespace: "DATETIME",
            functions: &[
                FamilyFunction { name: "AT", id: "datetime.at", signature: "DATETIME.AT(date, time, zone)", arity: Arity { min: 3, max: 3 } },
                FamilyFunction { name: "EARLIEST", id: "datetime.earliest", signature: "DATETIME.EARLIEST(list)", arity: Arity { min: 1, max: 1 } },
                FamilyFunction { name: "LATEST", id: "datetime.latest", signature: "DATETIME.LATEST(list)", arity: Arity { min: 1, max: 1 } },
                FamilyFunction { name: "SORT", id: "datetime.sort", signature: "DATETIME.SORT(list, order?)", arity: Arity { min: 1, max: 2 } },
                FamilyFunction { name: "PARSE", id: "datetime.parse", signature: "DATETIME.PARSE(text)", arity: Arity { min: 1, max: 1 } },
                FamilyFunction { name: "TO_DATE", id: "datetime.to_date", signature: "DATETIME.TO_DATE(datetime)", arity: Arity { min: 1, max: 1 } },
                FamilyFunction { name: "FORMAT", id: "datetime.format", signature: "DATETIME.FORMAT(datetime, pattern)", arity: Arity { min: 2, max: 2 } },
            ],
        },
        Family {
            namespace: "TEXT",
            functions: &[
                FamilyFunction { name: "REGEX_EXTRACT", id: "text.regex_extract", signature: "TEXT.REGEX_EXTRACT(text, pattern, group?)", arity: Arity { min: 2, max: 3 } },
                FamilyFunction { name: "SLUG", id: "text.slug", signature: "TEXT.SLUG(text)", arity: Arity { min: 1, max: 1 } },
                FamilyFunction { name: "PAIRS", id: "text.pairs", signature: "TEXT.PAIRS(record, separator?)", arity: Arity { min: 1, max: 2 } },
                FamilyFunction { name: "SERIALISE", id: "text.serialise", signature: "TEXT.SERIALISE(value, format)", arity: Arity { min: 2, max: 2 } },
                FamilyFunction { name: "SORT", id: "text.sort", signature: "TEXT.SORT(list, order?)", arity: Arity { min: 1, max: 2 } },
            ],
        },
        Family {
            namespace: "URL",
            functions: &[
                FamilyFunction { name: "HOST", id: "url.host", signature: "URL.HOST(text)", arity: Arity { min: 1, max: 1 } },
            ],
        },
        Family {
            namespace: "NUMBER",
            functions: &[
                FamilyFunction { name: "FORMAT", id: "number.format", signature: "NUMBER.FORMAT(number, style)", arity: Arity { min: 2, max: 2 } },
                FamilyFunction { name: "SUM", id: "number.sum", signature: "NUMBER.SUM(list)", arity: Arity { min: 1, max: 1 } },
                FamilyFunction { name: "AVERAGE", id: "number.average", signature: "NUMBER.AVERAGE(list)", arity: Arity { min: 1, max: 1 } },
                FamilyFunction { name: "SMALLEST", id: "number.smallest", signature: "NUMBER.SMALLEST(list)", arity: Arity { min: 1, max: 1 } },
                FamilyFunction { name: "LARGEST", id: "number.largest", signature: "NUMBER.LARGEST(list)", arity: Arity { min: 1, max: 1 } },
                FamilyFunction { name: "TO_PRECISION", id: "number.to_precision", signature: "NUMBER.TO_PRECISION(number, places)", arity: Arity { min: 2, max: 2 } },
                FamilyFunction { name: "SORT", id: "number.sort", signature: "NUMBER.SORT(list, order?)", arity: Arity { min: 1, max: 2 } },
                FamilyFunction { name: "TO_TEXT", id: "number.to_text", signature: "NUMBER.TO_TEXT(number)", arity: Arity { min: 1, max: 1 } },
                FamilyFunction { name: "POWER", id: "number.power", signature: "NUMBER.POWER(base, exponent)", arity: Arity { min: 2, max: 2 } },
                FamilyFunction { name: "MAX", id: "number.max", signature: "NUMBER.MAX(a, b)", arity: Arity { min: 2, max: 2 } },
                FamilyFunction { name: "MIN", id: "number.min", signature: "NUMBER.MIN(a, b)", arity: Arity { min: 2, max: 2 } },
                FamilyFunction { name: "MODULO", id: "number.modulo", signature: "NUMBER.MODULO(a, b)", arity: Arity { min: 2, max: 2 } },
                FamilyFunction { name: "TRUNCATE", id: "number.truncate", signature: "NUMBER.TRUNCATE(x)", arity: Arity { min: 1, max: 1 } },
                FamilyFunction { name: "SQUARE_ROOT", id: "number.square_root", signature: "NUMBER.SQUARE_ROOT(x)", arity: Arity { min: 1, max: 1 } },
                FamilyFunction { name: "EXPONENTIAL", id: "number.exponential", signature: "NUMBER.EXPONENTIAL(x)", arity: Arity { min: 1, max: 1 } },
                FamilyFunction { name: "LOGARITHM", id: "number.logarithm", signature: "NUMBER.LOGARITHM(x)", arity: Arity { min: 1, max: 1 } },
                FamilyFunction { name: "PRODUCT", id: "number.product", signature: "NUMBER.PRODUCT(list)", arity: Arity { min: 1, max: 1 } },
                FamilyFunction { name: "LOOSELY_EQUALS", id: "number.loosely_equals", signature: "NUMBER.LOOSELY_EQUALS(a, b, tolerance)", arity: Arity { min: 3, max: 3 } },
                FamilyFunction { name: "TO_BASE_TEXT", id: "number.to_base_text", signature: "NUMBER.TO_BASE_TEXT(n, base)", arity: Arity { min: 2, max: 2 } },
                FamilyFunction { name: "BASE_PARSE", id: "number.base_parse", signature: "NUMBER.BASE_PARSE(text, base)", arity: Arity { min: 2, max: 2 } },
                FamilyFunction { name: "BITWISE_AND", id: "number.bitwise_and", signature: "NUMBER.BITWISE_AND(a, b)", arity: Arity { min: 2, max: 2 } },
                FamilyFunction { name: "BITWISE_OR", id: "number.bitwise_or", signature: "NUMBER.BITWISE_OR(a, b)", arity: Arity { min: 2, max: 2 } },
                FamilyFunction { name: "BITWISE_EXCLUSIVE_OR", id: "number.bitwise_exclusive_or", signature: "NUMBER.BITWISE_EXCLUSIVE_OR(a, b)", arity: Arity { min: 2, max: 2 } },
                FamilyFunction { name: "BITWISE_NOT", id: "number.bitwise_not", signature: "NUMBER.BITWISE_NOT(n)", arity: Arity { min: 1, max: 1 } },
                FamilyFunction { name: "BITWISE_SHIFT_LEFT", id: "number.bitwise_shift_left", signature: "NUMBER.BITWISE_SHIFT_LEFT(n, by)", arity: Arity { min: 2, max: 2 } },
                FamilyFunction { name: "BITWISE_SHIFT_RIGHT", id: "number.bitwise_shift_right", signature: "NUMBER.BITWISE_SHIFT_RIGHT(n, by)", arity: Arity { min: 2, max: 2 } },
            ],
        },
        Family {
            namespace: "BOOLEAN",
            functions: &[
                FamilyFunction { name: "TO_TEXT", id: "boolean.to_text", signature: "BOOLEAN.TO_TEXT(boolean)", arity: Arity { min: 1, max: 1 } },
            ],
        },
        Family {
            namespace: "LIST",
            functions: &[
                FamilyFunction { name: "DISTINCT", id: "list.distinct", signature: "LIST.DISTINCT(list)", arity: Arity { min: 1, max: 1 } },
            ],
        },
        Family {
            namespace: "DICT",
            functions: &[
                FamilyFunction { name: "KEYS", id: "dict.keys", signature: "DICT.KEYS(dict)", arity: Arity { min: 1, max: 1 } },
                FamilyFunction { name: "VALUES", id: "dict.values", signature: "DICT.VALUES(dict)", arity: Arity { min: 1, max: 1 } },
                FamilyFunction { name: "ENTRIES", id: "dict.entries", signature: "DICT.ENTRIES(dict)", arity: Arity { min: 1, max: 1 } },
            ],
        },
    ],
};

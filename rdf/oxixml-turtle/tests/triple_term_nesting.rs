//! Triple terms nested without end: a term is written, compared and dropped by recursion, so a
//! document could overflow the stack with a few hundred kilobytes of `<<(`.
//!
//! The limit is the one of `oxixml-model`, whose term parser takes 128 levels.
#![cfg(feature = "rdf-12")]

use oxixml_turtle::{
    N3Parser, NQuadsParser, NTriplesParser, TriGParser, TurtleParser, TurtleSyntaxError,
};

const TOO_DEEP: &str = "Triple terms are nested more than 128 deep";

/// A triple whose object is `depth` triple terms, one in the other.
fn nested(depth: usize) -> String {
    format!(
        "<http://a/s> <http://a/p> {}<http://a/o> {}.\n<http://a/s> <http://a/p> <http://a/after> .\n",
        "<<( <http://a/s> <http://a/p> ".repeat(depth),
        ")>> ".repeat(depth),
    )
}

/// The number of statements read, and the messages of the errors.
fn read<T>(items: impl Iterator<Item = Result<T, TurtleSyntaxError>>) -> (usize, Vec<String>) {
    let mut statements = 0;
    let mut errors = Vec::new();
    for item in items {
        match item {
            Ok(_) => statements += 1,
            Err(error) => errors.push(error.message().to_owned()),
        }
    }
    (statements, errors)
}

fn read_all(document: &str) -> [(usize, Vec<String>); 5] {
    [
        read(NTriplesParser::new().for_slice(document)),
        read(NQuadsParser::new().for_slice(document)),
        read(TurtleParser::new().for_slice(document)),
        read(TriGParser::new().for_slice(document)),
        read(N3Parser::new().for_slice(document)),
    ]
}

#[test]
fn a_hundred_and_twenty_eight_levels_are_read() {
    for (index, result) in read_all(&nested(128)).into_iter().enumerate() {
        assert_eq!(result, (2, Vec::new()), "parser {index}");
    }
}

#[test]
fn one_level_more_is_an_error() {
    for (index, (_, errors)) in read_all(&nested(129)).into_iter().enumerate() {
        assert_eq!(
            errors.first().map(String::as_str),
            Some(TOO_DEEP),
            "parser {index}"
        );
    }
}

#[test]
fn a_very_deep_term_does_not_overflow_the_stack() {
    for (index, (_, errors)) in read_all(&nested(100_000)).into_iter().enumerate() {
        assert_eq!(
            errors.first().map(String::as_str),
            Some(TOO_DEEP),
            "parser {index}"
        );
    }
}

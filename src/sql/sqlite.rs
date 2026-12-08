use std::iter;

#[derive(Clone, Copy)]
enum Token<'a> {
    Word(&'a str),
    Semicolon,
    Dot,
    OpenParen,
    CloseParen,
    Parameter(&'a str),
    Other,
    Unclosed,
}

// Match SQLite's lexical rules, including its non-nesting block comments and
// bracket/backtick identifiers. Do not use the PostgreSQL dollar-quote scanner.
fn tokens(mut sql: &str) -> impl Iterator<Item = (usize, Token<'_>)> {
    let len = sql.len();
    iter::from_fn(move || {
        loop {
            sql = sql.trim_start_matches(|ch: char| {
                ch.is_ascii() && is_sqlite_space(ch as u8) || ch == '\u{feff}'
            });
            if sql.is_empty() {
                return None;
            }
            let start = len - sql.len();
            if let Some(comment) = sql.strip_prefix("--") {
                sql = comment.find('\n').map_or("", |end| &comment[end..]);
                continue;
            }
            if let Some(comment) = sql.strip_prefix("/*") {
                if let Some(end) = comment.find("*/") {
                    sql = &comment[end + 2..];
                    continue;
                }
                sql = "";
                return Some((start, Token::Unclosed));
            }

            let first = sql.as_bytes()[0];
            let (size, token) = match first {
                b';' => (1, Token::Semicolon),
                b'.' => (1, Token::Dot),
                b'(' => (1, Token::OpenParen),
                b')' => (1, Token::CloseParen),
                b'\'' | b'"' | b'`' | b'[' => quoted_token(sql, first),
                b'?' | b':' | b'@' | b'$' | b'#' => {
                    let size = parameter_size(sql.as_bytes());
                    (size, Token::Parameter(&sql[..size]))
                }
                _ if is_identifier_byte(first) => {
                    let end = sql
                        .bytes()
                        .position(|byte| !is_identifier_byte(byte))
                        .unwrap_or(sql.len());
                    (end, Token::Word(&sql[..end]))
                }
                _ => (1, Token::Other),
            };
            sql = &sql[size..];
            return Some((start, token));
        }
    })
}

fn is_identifier_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$') || !byte.is_ascii()
}

fn is_sqlite_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t'..=b'\r')
}

fn parameter_size(sql: &[u8]) -> usize {
    let mut index = 1;
    if sql[0] == b'?' {
        return index + sql[1..].iter().take_while(|b| b.is_ascii_digit()).count();
    }
    let mut has_name = false;
    while let Some(&byte) = sql.get(index) {
        if is_identifier_byte(byte) {
            has_name = true;
            index += 1;
        } else if sql[index..].starts_with(b"::") {
            index += 2;
        } else if byte == b'(' && has_name {
            index += 1;
            while let Some(&byte) = sql.get(index) {
                if is_sqlite_space(byte) || byte == 0 {
                    break;
                }
                index += 1;
                if byte == b')' {
                    break;
                }
            }
            break;
        } else {
            break;
        }
    }
    index
}

fn quoted_token(sql: &str, first: u8) -> (usize, Token<'_>) {
    let last = if first == b'[' { b']' } else { first };
    let mut bytes = sql.bytes().enumerate().skip(1).peekable();
    while let Some((index, byte)) = bytes.next() {
        if byte == last {
            if first != b'[' && bytes.peek().is_some_and(|&(_, next)| next == last) {
                bytes.next();
            } else {
                return (index + 1, Token::Other);
            }
        }
    }
    (sql.len(), Token::Unclosed)
}

#[derive(Clone, Copy, Default)]
enum Statement {
    #[default]
    Start,
    Explain,
    QueryPlan,
    Plan,
    Create,
    Temp,
    Trigger,
    TriggerSemicolon,
    TriggerEnd,
    Normal,
}

impl Statement {
    fn token(self, token: Token<'_>) -> Self {
        match (self, token) {
            (Self::Start, Token::Word(word)) if word.eq_ignore_ascii_case("explain") => {
                Self::Explain
            }
            (Self::Explain, Token::Word(word)) if word.eq_ignore_ascii_case("query") => {
                Self::QueryPlan
            }
            (Self::QueryPlan, Token::Word(word)) if word.eq_ignore_ascii_case("plan") => Self::Plan,
            (Self::Start | Self::Explain | Self::Plan, Token::Word(word))
                if word.eq_ignore_ascii_case("create") =>
            {
                Self::Create
            }
            (Self::Create, Token::Word(word))
                if word.eq_ignore_ascii_case("temp") || word.eq_ignore_ascii_case("temporary") =>
            {
                Self::Temp
            }
            (Self::Create | Self::Temp, Token::Word(word))
                if word.eq_ignore_ascii_case("trigger") =>
            {
                Self::Trigger
            }
            (Self::Trigger | Self::TriggerSemicolon, Token::Semicolon) => Self::TriggerSemicolon,
            (Self::TriggerSemicolon, Token::Word(word)) if word.eq_ignore_ascii_case("end") => {
                Self::TriggerEnd
            }
            (Self::Trigger | Self::TriggerSemicolon | Self::TriggerEnd, _) => Self::Trigger,
            (_, _) => Self::Normal,
        }
    }
}

pub(super) fn split_complete_statements(input: &str) -> (Vec<String>, String) {
    let mut statements = Vec::new();
    let mut start = 0;
    let mut state = Statement::Start;

    for (index, token) in tokens(input) {
        if matches!(token, Token::Semicolon)
            && !matches!(state, Statement::Trigger | Statement::TriggerSemicolon)
        {
            if !matches!(state, Statement::Start) {
                statements.push(input[start..=index].trim_ascii().to_owned());
            }
            start = index + 1;
            state = Statement::Start;
        } else {
            state = state.token(token);
        }
    }

    let rest = if matches!(state, Statement::Start) {
        String::new()
    } else {
        input[start..].to_owned()
    };
    (statements, rest)
}

pub fn is_read_only_statement(input: &str) -> bool {
    let mut tokens = tokens(input).map(|(_, token)| token);
    let first = next_keyword(&mut tokens);
    if first == "pragma" {
        return is_read_only_pragma(tokens);
    }
    let keyword = if first == "explain" {
        explained_keyword(&mut tokens)
    } else {
        first
    };
    // Some PRAGMAs have side effects at prepare time, even under EXPLAIN.
    match keyword.as_str() {
        "select" | "values" => true,
        "with" => {
            first_keyword_after_ctes(tokens).is_some_and(|word| matches!(word, "select" | "values"))
        }
        _ => false,
    }
}

fn next_keyword<'a>(tokens: &mut impl Iterator<Item = Token<'a>>) -> String {
    match tokens.next() {
        Some(Token::Word(word)) => word.to_ascii_lowercase(),
        _ => String::new(),
    }
}

fn explained_keyword<'a>(tokens: &mut impl Iterator<Item = Token<'a>>) -> String {
    let next = next_keyword(tokens);
    if next == "query" && next_keyword(tokens) == "plan" {
        next_keyword(tokens)
    } else {
        next
    }
}

pub fn transaction_conflict(input: &str) -> bool {
    let mut tokens = tokens(input).map(|(_, token)| token);
    match next_keyword(&mut tokens).as_str() {
        "explain" => explained_keyword(&mut tokens) == "pragma",
        "begin" | "commit" | "end" | "release" | "rollback" | "savepoint" | "attach" | "detach"
        | "pragma" | "vacuum" => true,
        _ => false,
    }
}

fn is_read_only_pragma<'a>(mut tokens: impl Iterator<Item = Token<'a>>) -> bool {
    let Some(Token::Word(mut name)) = tokens.next() else {
        return false;
    };
    let mut next = tokens.next();
    if matches!(next, Some(Token::Dot)) {
        let Some(Token::Word(pragma)) = tokens.next() else {
            return false;
        };
        name = pragma;
        next = tokens.next();
    }
    match name.to_ascii_lowercase().as_str() {
        // These pragmas are introspection-only, including with a table/index argument.
        "collation_list" | "compile_options" | "database_list" | "foreign_key_check"
        | "foreign_key_list" | "function_list" | "index_info" | "index_list" | "index_xinfo"
        | "integrity_check" | "module_list" | "pragma_list" | "quick_check" | "table_info"
        | "table_list" | "table_xinfo" => true,
        // These can change settings if assigned or given an argument.
        "foreign_keys" | "journal_mode" | "query_only" | "schema_version" | "user_version" => {
            next.is_none() || matches!(next, Some(Token::Semicolon))
        }
        _ => false,
    }
}

pub fn statement_keyword(input: &str) -> Option<String> {
    let mut tokens = tokens(input).map(|(_, token)| token);
    let Token::Word(first) = tokens.next()? else {
        return None;
    };
    if !first.eq_ignore_ascii_case("with") {
        return Some(first.to_ascii_lowercase());
    }

    Some(
        first_keyword_after_ctes(tokens)
            .unwrap_or("with")
            .to_owned(),
    )
}

fn first_keyword_after_ctes<'a>(tokens: impl Iterator<Item = Token<'a>>) -> Option<&'static str> {
    let mut depth = 0usize;
    let mut after_as = false;
    // The main statement follows the final parenthesized CTE body. Only
    // recognize it after the body, not after an optional CTE column list.
    let mut after_cte = false;
    for token in tokens {
        match token {
            Token::OpenParen => {
                depth += 1;
                after_cte = false;
            }
            Token::CloseParen => {
                depth = depth.saturating_sub(1);
                after_cte = depth == 0 && after_as;
                if after_cte {
                    after_as = false;
                }
            }
            Token::Word(word) if after_cte => {
                return ["select", "values", "insert", "replace", "update", "delete"]
                    .into_iter()
                    .find(|candidate| word.eq_ignore_ascii_case(candidate));
            }
            Token::Word(word) if depth == 0 && word.eq_ignore_ascii_case("as") => {
                after_as = true;
            }
            _ => after_cte = false,
        }
    }
    None
}

pub fn has_returning(input: &str) -> bool {
    let mut depth = 0usize;
    tokens(input).any(|(_, token)| match token {
        Token::OpenParen => {
            depth += 1;
            false
        }
        Token::CloseParen => {
            depth = depth.saturating_sub(1);
            false
        }
        Token::Word(word) => depth == 0 && word.eq_ignore_ascii_case("returning"),
        _ => false,
    })
}

pub fn parameters(input: &str) -> impl Iterator<Item = (usize, Option<&str>)> {
    tokens(input).filter_map(|(start, token)| match token {
        Token::Parameter(parameter) => Some((start, Some(parameter))),
        Token::Unclosed => Some((start, None)),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_only_after_the_end_of_a_trigger() {
        let trigger = "create temp trigger audit after insert on events begin \
                       insert into log values (case when new.id > 0 then ';' end); \
                       update counts set n = n + 1; end;";
        let sql = format!("{trigger} select [a;b], `c;d` from t;");

        let (statements, rest) = split_complete_statements(&sql);

        assert_eq!(statements, [trigger, "select [a;b], `c;d` from t;"]);
        assert!(rest.is_empty());
    }

    #[test]
    fn ignores_comments_after_complete_sql() {
        let sql = "/* non-nesting /* comment */ select 1; -- done";

        let (statements, rest) = split_complete_statements(sql);

        assert_eq!(statements, ["/* non-nesting /* comment */ select 1;"]);
        assert!(rest.is_empty());
    }
}

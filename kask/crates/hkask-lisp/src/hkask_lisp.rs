#![forbid(unsafe_code)]
#![warn(clippy::let_underscore_future)]
//! Sandboxed Lisp interpreter for deterministic manifest compute steps.
//!
//! Design goals (following `rust_lisp` by brundonsmith, `zk-ref-open` `rust-lisp-carrier-repo-readme.md`):
//! - Small footprint, no runtime dependencies beyond serde_json
//! - No I/O, no filesystem, no network, no environment variable access
//! - Bounded recursion depth (1024) and bounded evaluation steps (100000)
//! - JSON-native: input env is `serde_json::Value`, output is `serde_json::Value`
//! - JSON objects become association lists — the classic Lisp data structure
//!
//! The interpreter supports a minimal but practical Lisp subset:
//!   Special forms: quote, if, let, lambda, define, begin, and, or, not, cond
//!   Built-in functions: car, cdr, cons, list, length, nth, reverse,
//!     +, -, *, /, =, !=, <, <=, >, >=, is_null, numberp, listp, stringp,
//!     assoc, assoc!, append, string=, string-contains, starts-with,
//!     ends-with, concat, boundary-ok, ascii-name-ok, abs, sqrt, max, min, eq,
//!     member
//!
//! Integer arithmetic is checked (overflow is a typed `Runtime` error, never
//! a silent wrap), and all-Int comparisons/extrema are exact i64. Float
//! operations require finite operands/results and exact integer-to-f64
//! promotion; division still returns a Float.
//!
//! `assoc` is defensive on `Nil` and `String` (LLM step outputs that reached
//! forms as JSON strings return nil so `is_null` guards work), while
//! rejecting non-string primitive scalars (`Int`, `Float`, `Bool`) as the
//! alist argument.
//!
//! # Absent-key convention (`assoc` vs `assoc!`, operator ruling 2026-10-14)
//!
//! - `(assoc key alist)` returns `nil` when `key` is absent; `(string= nil "x")`
//!   returns `false` (null-safe for optional fields, while non-string scalars
//!   like `(string= 1 "1")` error with `TypeError`).
//! - `(assoc! key alist)` is the strict required-key lookup: when `key` is
//!   absent, it errors with `Runtime` naming the missing key and the sorted
//!   list of available keys on `alist` — closing the absent-key vacuity trap
//!   (where a misspelled key like `"tier"` instead of `"verdict"` silently
//!   returned `nil` on every element).
//!
//! # Infix Operator Notation
//!
//! Infix is a token-level rewrite BEFORE parsing (all five behaviors
//! verified live and pinned by `infix_expansion_behavior_is_pinned`):
//! - Bare `a + b` expands to `(+ a b)`; chained same-operator `a + b + c`
//!   folds to `(+ a b c)`.
//! - MIXED operators do NOT associate: `1 + 2 * 3` parses as three
//!   top-level forms `(+ 1 2)`, `*`, `3` and the last form's value (3)
//!   wins.
//! - A PARENTHESIZED `(a + b)` double-wraps to `((+ a b))` and errors
//!   (expected callable) — NOT equivalent to `(+ a b)`.
//! - The rewriter also fires inside prefix forms: `(- 5 - 3)` becomes
//!   `(- (- 5 3))` → -2.
//! Prefer prefix forms around `let`, `if`, recursion, and nested logic.
//!
//! # Security
//!
//! No `eval` builtin (Lisp code cannot evaluate arbitrary strings). No
//! `load` or `require`. The environment is immutable from Lisp's perspective
//! (define mutates a local scope discarded after evaluation). Bounded by
//! `max_steps` and `max_depth` at the sandbox entry points; lower-level raw
//! APIs remain caller-managed.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::Value;
use thiserror::Error;

/// Provisional H4A source admission ceiling in UTF-8 bytes, not an H4C safety measurement.
pub const MAX_SOURCE_BYTES: usize = 65_536;
/// Provisional H4A raw JSON env ceiling; enforced by the tool before decoding.
pub const MAX_ENV_JSON_BYTES: usize = 1_048_576;
/// Default evaluation step budget for `parse`, `eval`, and `eval_sandboxed`.
pub const DEFAULT_MAX_STEPS: u64 = 100_000;
/// Default evaluation recursion depth budget for `parse`, `eval`, and `eval_sandboxed`.
pub const DEFAULT_MAX_DEPTH: u64 = 1_024;
/// Provisional H4A requested-work ceiling; the default remains `DEFAULT_MAX_STEPS`.
pub const MAX_STEPS: u64 = 2_000_000;
/// Provisional H4A requested-depth ceiling; the default remains `DEFAULT_MAX_DEPTH`.
pub const MAX_DEPTH: u64 = 8192;
/// Repository skill-gate source ceiling: twice the public tool ceiling.
pub const MAX_SKILL_GATE_SOURCE_BYTES: usize = 2 * MAX_SOURCE_BYTES;
/// Repository skill-gate raw JSON env ceiling, enforced by the gate CLI.
pub const MAX_SKILL_GATE_ENV_JSON_BYTES: usize = 2 * MAX_ENV_JSON_BYTES;
/// Repository skill-gate requested-work ceiling: twice the public tool ceiling.
pub const MAX_SKILL_GATE_STEPS: u64 = 2 * MAX_STEPS;

#[derive(Clone, Copy)]
struct EvalCeiling {
    source_bytes: usize,
    steps: u64,
    depth: u64,
}

const DEFAULT_EVAL_CEILING: EvalCeiling = EvalCeiling {
    source_bytes: MAX_SOURCE_BYTES,
    steps: MAX_STEPS,
    depth: MAX_DEPTH,
};
const SKILL_GATE_EVAL_CEILING: EvalCeiling = EvalCeiling {
    source_bytes: MAX_SKILL_GATE_SOURCE_BYTES,
    steps: MAX_SKILL_GATE_STEPS,
    depth: MAX_DEPTH,
};
/// H4B ceiling for the pretty JSON result document, excluding tool/MCP envelopes.
pub const MAX_OUTPUT_BYTES: usize = 1_048_576;
/// Maximum UTF-8 byte length of any single `LispValue::String` (4 MiB).
pub const MAX_VALUE_STRING_BYTES: usize = 4 * 1_048_576;
/// Maximum element count of any single `LispValue::List` spine.
pub const MAX_LIST_ELEMENTS: usize = 65_536;
/// Maximum simultaneously live retained scopes in a sandboxed invocation.
const MAX_RETAINED_SCOPES: usize = 16_384;

// ── Error type ─────────────────────────────────────────────────────────────

#[derive(Debug, Error)]
pub enum LispError {
    #[error("parse error: {0}")]
    Parse(String),
    #[error("runtime error: {0}")]
    Runtime(String),
    #[error("Lisp work exceeded max_steps ({0}) — input, computation, or output is too large")]
    StepLimitExceeded(u64),
    #[error("Lisp exceeded max_depth ({0}) — input nesting or evaluation recursion is too deep")]
    DepthLimitExceeded(u64),
    #[error("Lisp output exceeds the JSON nesting limit ({0})")]
    OutputDepthLimitExceeded(u64),
    #[error("type error: expected {expected}, got {actual}")]
    TypeError { expected: String, actual: String },
    #[error("unbound symbol: {0}")]
    UnboundSymbol(String),
    #[error("arity error: {0}")]
    Arity(String),
    #[error("Lisp evaluation cancelled")]
    Cancelled,
}

// ── Lisp value ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub enum LispValue {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(Rc<str>),
    Symbol(Rc<str>),
    /// Linked list (cons cells). `Rc` makes cloning cheap.
    List(Rc<List>),
    /// First-class function (closure capturing its definition environment).
    Lambda {
        params: Rc<[Rc<str>]>,
        body: Rc<LispValue>,
        env: Rc<RefCell<Env>>,
    },
    /// Native Rust function.
    NativeFunc(NativeFn),
}

/// Linked list — mirrors `rust_lisp::List`.
#[derive(Debug, Clone)]
pub struct List {
    pub head: LispValue,
    pub tail: Option<Rc<List>>,
    len: usize,
}

impl Drop for List {
    #[stacksafe::stacksafe]
    fn drop(&mut self) {
        // Drop nested heads on a growable stack and flat tails iteratively.
        drop(std::mem::replace(&mut self.head, LispValue::Nil));
        let mut tail = self.tail.take();
        while let Some(node) = tail {
            match Rc::try_unwrap(node) {
                Ok(mut node) => tail = node.tail.take(),
                Err(_) => break,
            }
        }
    }
}

impl List {
    pub fn nil() -> Rc<List> {
        Rc::new(List {
            head: LispValue::Nil,
            tail: None,
            len: 0,
        })
    }

    pub fn cons(head: LispValue, tail: Rc<List>) -> Rc<List> {
        let len = if tail.is_nil() {
            1
        } else {
            tail.len.saturating_add(1)
        };
        Rc::new(List {
            head,
            tail: Some(tail),
            len,
        })
    }

    pub fn is_nil(&self) -> bool {
        matches!(self.head, LispValue::Nil) && self.tail.is_none()
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.is_nil()
    }

    fn iter(&self) -> impl Iterator<Item = &LispValue> {
        std::iter::successors(Some(self), |node| node.tail.as_deref())
            .take_while(|node| !node.is_nil())
            .map(|node| &node.head)
    }

    pub fn to_vec(&self) -> Vec<LispValue> {
        self.iter().cloned().collect()
    }

    pub fn from_vec(items: Vec<LispValue>) -> Rc<List> {
        let mut list = List::nil();
        for item in items.into_iter().rev() {
            list = List::cons(item, list);
        }
        list
    }
}

pub type NativeFn =
    fn(&Rc<RefCell<Env>>, &[LispValue], &mut EvalBudget) -> Result<LispValue, LispError>;

impl PartialEq for LispValue {
    #[stacksafe::stacksafe]
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (LispValue::Nil, LispValue::Nil) => true,
            (LispValue::Bool(a), LispValue::Bool(b)) => a == b,
            (LispValue::Int(a), LispValue::Int(b)) => a == b,
            (LispValue::Float(a), LispValue::Float(b)) => a == b,
            (LispValue::String(a), LispValue::String(b)) => a == b,
            (LispValue::Symbol(a), LispValue::Symbol(b)) => a == b,
            (LispValue::List(a), LispValue::List(b)) => a.to_vec() == b.to_vec(),
            // Lambdas and native functions are never structurally equal —
            // comparing closures by value is unsound. Two distinct lambda
            // values are always unequal, even if they have the same source.
            // This is correct for `assoc` (which compares keys, not functions)
            // and for `=` (which should only be called on numbers). The
            // wildcard also covers every cross-variant pair.
            _ => false,
        }
    }
}

// ── Environment ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct Env {
    pub vars: HashMap<String, LispValue>,
    pub parent: Option<Rc<RefCell<Env>>>,
}

impl Env {
    pub fn new_root() -> Self {
        let mut vars = HashMap::new();
        for (name, f) in default_builtins() {
            vars.insert(name.to_string(), LispValue::NativeFunc(f));
        }
        // `t` is the canonical truth constant — bound in the root env so it
        // resolves to Bool(true) when referenced as a bare symbol (e.g. the
        // default clause of `cond`: `(t default)`). A `let` binding named `t`
        // shadows it, which is correct Lisp behavior.
        vars.insert("t".to_string(), LispValue::Bool(true));
        Env { vars, parent: None }
    }

    pub fn child(parent: Rc<RefCell<Env>>) -> Self {
        Env {
            vars: HashMap::new(),
            parent: Some(parent),
        }
    }

    pub fn lookup(&self, sym: &str) -> Option<LispValue> {
        self.vars
            .get(sym)
            .cloned()
            .or_else(|| self.parent.as_ref().and_then(|p| p.borrow().lookup(sym)))
    }

    pub fn define(&mut self, name: String, value: LispValue) {
        self.vars.insert(name, value);
    }
}

// ── Parser ─────────────────────────────────────────────────────────────────

pub fn parse(source: &str) -> Result<Vec<LispValue>, LispError> {
    parse_with_budget(
        source,
        &mut EvalBudget::new(DEFAULT_MAX_STEPS, DEFAULT_MAX_DEPTH),
        DEFAULT_EVAL_CEILING.source_bytes,
    )
}

fn parse_with_budget(
    source: &str,
    budget: &mut EvalBudget,
    max_source_bytes: usize,
) -> Result<Vec<LispValue>, LispError> {
    // Refuse oversized input before tokenization allocates a copy of every token.
    if source.len() > max_source_bytes {
        return Err(LispError::Parse(format!(
            "source requested {} UTF-8 bytes; allowed {max_source_bytes}",
            source.len()
        )));
    }
    budget.charge(source.len())?;
    let tokens = tokenize(source, budget)?;
    let tokens = expand_infix(&tokens, budget)?;
    let mut forms = Vec::new();
    let mut rest: &[Token] = &tokens;
    while !rest.is_empty() {
        let (form, next) = parse_form(rest, budget)?;
        forms.push(form);
        rest = next;
    }
    Ok(forms)
}

/// Operators that support infix notation: `a + b` → `(+ a b)`.
const INFIX_OPERATORS: &[&str] = &["+", "-", "*", "/", "=", "!=", "<", "<=", ">", ">="];

/// Transform infix operator triplets to prefix form at the token level.
///
/// Scans the token stream for patterns like `a + b` (where the middle token
/// is an operator and the surrounding tokens are not parens) and rewrites them
/// to `(+ a b)`. Handles chained same-operator expressions: `a + b + c` →
/// `(+ a b c)`. Does NOT support operator precedence — mixing operators
/// requires explicit parentheses: `(a + b) * c` works, `a + b * c` does not.
///
/// This is a pre-processing step before `parse_form` — the evaluator sees
/// only standard prefix S-expressions.
fn expand_infix(tokens: &[Token], budget: &EvalBudget) -> Result<Vec<Token>, LispError> {
    let mut out = Vec::with_capacity(tokens.len());
    let mut i = 0;
    while i < tokens.len() {
        check_cancellation(budget.cancellation.as_deref(), "infix", 1)?;
        // Check if tokens[i] is an atom (not a paren or quote) followed by
        // an operator followed by another atom.
        if i + 2 < tokens.len()
            && is_infix_context(&tokens[i].text)
            && INFIX_OPERATORS.contains(&tokens[i + 1].text.as_str())
            && is_infix_context(&tokens[i + 2].text)
        {
            // Collect the operator and all chained operands: a + b + c → (+ a b c)
            let op = tokens[i + 1].clone();
            let mut operands = vec![tokens[i].clone()];
            let mut j = i + 1;
            while j + 1 < tokens.len()
                && tokens[j].text == op.text
                && is_infix_context(&tokens[j + 1].text)
            {
                check_cancellation(budget.cancellation.as_deref(), "infix", 2)?;
                operands.push(tokens[j + 1].clone());
                j += 2;
            }
            // Emit: ( op operand1 operand2 ... ) — synthetic parens carry the
            // offsets of the expression's first and last tokens.
            out.push(Token {
                text: "(".to_string(),
                offset: tokens[i].offset,
            });
            out.push(op);
            for operand in &operands {
                check_cancellation(budget.cancellation.as_deref(), "infix", 1)?;
                out.push(operand.clone());
            }
            out.push(Token {
                text: ")".to_string(),
                offset: tokens[j - 1].offset,
            });
            i = j;
        } else {
            out.push(tokens[i].clone());
            i += 1;
        }
    }
    Ok(out)
}

/// Check if a token is a valid context for infix transformation — it's an
/// atom (symbol, number, string, true, false, nil) but not a paren or quote.
fn is_infix_context(tok: &str) -> bool {
    tok != "(" && tok != ")" && tok != "'"
}

/// A token with its byte offset in the source, so parse errors can name the
/// location instead of leaving the caller to bisect a hand-transcribed form.
#[derive(Debug, Clone)]
struct Token {
    text: String,
    offset: usize,
}

fn tokenize(source: &str, budget: &EvalBudget) -> Result<Vec<Token>, LispError> {
    let mut tokens = Vec::new();
    let mut chars = source.char_indices().peekable();
    while let Some(&(offset, c)) = chars.peek() {
        check_cancellation(budget.cancellation.as_deref(), "source", offset)?;
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        if c == ';' {
            for (offset, c) in chars.by_ref() {
                check_cancellation(budget.cancellation.as_deref(), "source", offset)?;
                if c == '\n' {
                    break;
                }
            }
            continue;
        }
        if c == '(' || c == ')' || c == '\'' {
            tokens.push(Token {
                text: c.to_string(),
                offset,
            });
            chars.next();
            continue;
        }
        if c == '"' {
            let start = offset;
            chars.next();
            let mut s = String::from("\"");
            let mut closed = false;
            while let Some(&(offset, c)) = chars.peek() {
                check_cancellation(budget.cancellation.as_deref(), "source", offset)?;
                chars.next();
                s.push(c);
                if c == '\\' {
                    if let Some(&(offset, next)) = chars.peek() {
                        check_cancellation(budget.cancellation.as_deref(), "source", offset)?;
                        chars.next();
                        s.push(next);
                    }
                    continue;
                }
                if c == '"' {
                    closed = true;
                    break;
                }
            }
            if !closed {
                return Err(LispError::Parse(format!(
                    "unterminated string literal at byte {start}: no unescaped closing quote"
                )));
            }
            tokens.push(Token {
                text: s,
                offset: start,
            });
            continue;
        }
        let start = offset;
        let mut atom = String::new();
        while let Some(&(offset, c)) = chars.peek() {
            check_cancellation(budget.cancellation.as_deref(), "source", offset)?;
            if c.is_whitespace() || c == '(' || c == ')' || c == ';' || c == '\'' {
                break;
            }
            atom.push(c);
            chars.next();
        }
        if !atom.is_empty() {
            tokens.push(Token {
                text: atom,
                offset: start,
            });
        }
    }
    check_cancellation(budget.cancellation.as_deref(), "source", source.len())?;
    Ok(tokens)
}

#[stacksafe::stacksafe]
fn parse_form<'a>(
    tokens: &'a [Token],
    budget: &mut EvalBudget,
) -> Result<(LispValue, &'a [Token]), LispError> {
    budget.tick()?;
    if tokens.is_empty() {
        return Err(LispError::Parse("unexpected end of input".into()));
    }
    let tok = &tokens[0].text;
    let offset = tokens[0].offset;
    let rest = &tokens[1..];

    if tok == "(" {
        budget.enter()?;
        let mut items = Vec::new();
        let mut remaining = rest;
        loop {
            if remaining.is_empty() {
                return Err(LispError::Parse(format!(
                    "unbalanced parenthesis: '(' at byte {offset} has no closing ')'"
                )));
            }
            if remaining[0].text == ")" {
                budget.exit();
                return Ok((LispValue::List(budget.make_list(items)?), &remaining[1..]));
            }
            let (form, next) = parse_form(remaining, budget)?;
            items.push(form);
            remaining = next;
        }
    }
    if tok == ")" {
        return Err(LispError::Parse(format!("unexpected ')' at byte {offset}")));
    }
    if tok == "'" {
        budget.enter()?;
        let (form, next) = parse_form(rest, budget)?;
        budget.exit();
        let quoted =
            LispValue::List(budget.make_list(vec![LispValue::Symbol("quote".into()), form])?);
        return Ok((quoted, next));
    }
    Ok((parse_atom(tok, budget)?, rest))
}

fn parse_atom(tok: &str, budget: &EvalBudget) -> Result<LispValue, LispError> {
    budget.check_cancelled()?;
    if tok.starts_with('"') && tok.ends_with('"') && tok.len() >= 2 {
        return Ok(LispValue::String(unescape_string(
            &tok[1..tok.len() - 1],
            budget,
        )?));
    }
    if let Ok(i) = tok.parse::<i64>() {
        return Ok(LispValue::Int(i));
    }
    let digits = tok.strip_prefix(['+', '-']).unwrap_or(tok);
    let mut integer_spelling = !digits.is_empty();
    for byte in digits.bytes() {
        check_cancellation(budget.cancellation.as_deref(), "numeric-source", 1)?;
        if !byte.is_ascii_digit() {
            integer_spelling = false;
            break;
        }
    }
    if integer_spelling {
        return Err(LispError::Parse(format!(
            "integer literal {tok} is outside signed i64 range ({}..={})",
            i64::MIN,
            i64::MAX
        )));
    }
    if let Ok(f) = tok.parse::<f64>() {
        if !f.is_finite() {
            return Err(LispError::Parse(format!(
                "non-finite numeric literal {tok}; use a finite f64 value"
            )));
        }
        return Ok(LispValue::Float(f));
    }
    Ok(match tok {
        "true" => LispValue::Bool(true),
        "false" => LispValue::Bool(false),
        "nil" => LispValue::Nil,
        _ => LispValue::Symbol(Rc::from(tok)),
    })
}

fn unescape_string(s: &str, budget: &EvalBudget) -> Result<Rc<str>, LispError> {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        check_cancellation(
            budget.cancellation.as_deref(),
            "unescape",
            s.len() - chars.as_str().len(),
        )?;
        if c == '\\' {
            let next = chars.next();
            check_cancellation(
                budget.cancellation.as_deref(),
                "unescape",
                s.len() - chars.as_str().len(),
            )?;
            match next {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('"') => out.push('"'),
                Some('\\') | None => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
            }
        } else {
            out.push(c);
        }
    }
    if out.len() > MAX_VALUE_STRING_BYTES {
        return Err(LispError::Runtime(format!(
            "string byte length {} exceeds MAX_VALUE_STRING_BYTES ({MAX_VALUE_STRING_BYTES})",
            out.len()
        )));
    }
    Ok(Rc::from(out))
}

// The caller stores true with Release; no invocation clears or resets it.
// Test observers run before the load, so a parked real worker resumes into the
// same checkpoint that must observe the caller's cancellation request.
fn check_cancellation(
    cancellation: Option<&AtomicBool>,
    _phase: &'static str,
    _units: usize,
) -> Result<(), LispError> {
    #[cfg(test)]
    tests::observe_checkpoint(_phase, _units);
    if cancellation.is_some_and(|flag| flag.load(Ordering::Acquire)) {
        return Err(LispError::Cancelled);
    }
    Ok(())
}

// ── Evaluator ───────────────────────────────────────────────────────────────

#[derive(Debug, Default)]
struct InvocationScopes {
    scopes: RefCell<Vec<Weak<RefCell<Env>>>>,
}

impl Drop for InvocationScopes {
    fn drop(&mut self) {
        // Hold every survivor before breaking any links, including cycles in
        // child scopes no longer reachable from the root. Weak tracking lets
        // acyclic call scopes release their payloads during evaluation.
        let survivors: Vec<_> = self
            .scopes
            .get_mut()
            .iter()
            .filter_map(Weak::upgrade)
            .collect();
        for scope in &survivors {
            let mut scope = scope.borrow_mut();
            scope.vars.clear();
            scope.parent = None;
        }
    }
}

#[derive(Debug, Clone)]
pub struct EvalBudget {
    pub max_steps: u64,
    pub max_depth: u64,
    steps_used: u64,
    depth_current: u64,
    invocation_scopes: Option<Rc<InvocationScopes>>,
    cancellation: Option<Arc<AtomicBool>>,
}

impl EvalBudget {
    pub fn new(max_steps: u64, max_depth: u64) -> Self {
        EvalBudget {
            max_steps,
            max_depth,
            steps_used: 0,
            depth_current: 0,
            invocation_scopes: None,
            cancellation: None,
        }
    }

    fn check_cancelled(&self) -> Result<(), LispError> {
        check_cancellation(self.cancellation.as_deref(), "work", 0)
    }

    fn collect_list(&self, list: &List) -> Result<Vec<LispValue>, LispError> {
        // Keep the checked walk explicit rather than collecting through Result's shunt.
        let mut values = Vec::new();
        for (index, value) in list.iter().enumerate() {
            check_cancellation(self.cancellation.as_deref(), "list", index)?;
            values.push(value.clone());
        }
        Ok(values)
    }

    fn make_list(&self, items: Vec<LispValue>) -> Result<Rc<List>, LispError> {
        if items.len() > MAX_LIST_ELEMENTS {
            return Err(LispError::Runtime(format!(
                "list length {} exceeds MAX_LIST_ELEMENTS ({MAX_LIST_ELEMENTS})",
                items.len()
            )));
        }
        let mut list = List::nil();
        for (index, item) in items.into_iter().rev().enumerate() {
            check_cancellation(self.cancellation.as_deref(), "list-build", index)?;
            list = List::cons(item, list);
        }
        Ok(list)
    }

    fn lookup(&self, env: &Env, symbol: &str) -> Result<Option<LispValue>, LispError> {
        check_cancellation(self.cancellation.as_deref(), "lookup", 1)?;
        if let Some(value) = env.vars.get(symbol) {
            return Ok(Some(value.clone()));
        }
        let mut parent = env.parent.clone();
        while let Some(scope) = parent {
            check_cancellation(self.cancellation.as_deref(), "lookup", 1)?;
            let scope = scope.borrow();
            if let Some(value) = scope.vars.get(symbol) {
                return Ok(Some(value.clone()));
            }
            parent = scope.parent.clone();
        }
        Ok(None)
    }

    fn new_scope(&mut self, env: Env) -> Result<Rc<RefCell<Env>>, LispError> {
        if let Some(registry) = self.invocation_scopes.clone() {
            // Prepay registration and cleanup traversal before allocating or
            // tracking the scope. Drop stays infallible; this is not a heap quota.
            self.charge(2)?;
            let mut scopes = registry.scopes.borrow_mut();
            if scopes.len() >= MAX_RETAINED_SCOPES {
                scopes.retain(|weak| weak.strong_count() > 0);
                if scopes.len() >= MAX_RETAINED_SCOPES {
                    return Err(LispError::Runtime(format!(
                        "retained scope limit ({MAX_RETAINED_SCOPES}) exceeded — too many simultaneously live closures/environments"
                    )));
                }
            }
        }
        let scope = Rc::new(RefCell::new(env));
        if let Some(registry) = &self.invocation_scopes {
            registry.scopes.borrow_mut().push(Rc::downgrade(&scope));
        }
        #[cfg(test)]
        tests::observe_scope(&scope);
        Ok(scope)
    }

    fn tick(&mut self) -> Result<(), LispError> {
        self.charge(1)
    }

    fn charge(&mut self, work: usize) -> Result<(), LispError> {
        self.check_cancelled()?;
        let work = u64::try_from(work).map_err(|_| LispError::StepLimitExceeded(self.max_steps))?;
        if work > self.max_steps.saturating_sub(self.steps_used) {
            return Err(LispError::StepLimitExceeded(self.max_steps));
        }
        self.steps_used += work;
        Ok(())
    }

    fn enter(&mut self) -> Result<(), LispError> {
        if self.depth_current >= self.max_depth {
            return Err(LispError::DepthLimitExceeded(self.max_depth));
        }
        self.depth_current += 1;
        Ok(())
    }

    fn exit(&mut self) {
        self.depth_current = self.depth_current.saturating_sub(1);
    }
}

pub fn eval(env: Rc<RefCell<Env>>, form: &LispValue) -> Result<LispValue, LispError> {
    // Depth 1024: recursive helpers consume 2–4 frames per list element, so
    // the former 64 overflowed at ~16 elements — real-scale validation lists
    // failed their first attempt. Infinite recursion still trips immediately.
    let mut budget = EvalBudget::new(DEFAULT_MAX_STEPS, DEFAULT_MAX_DEPTH);
    eval_with_budget(env, form, &mut budget)
}

/// Depth is checked only for compound forms (lists) — atoms don't recurse
/// and don't consume stack frames. This prevents the depth budget from being
/// exhausted by argument evaluation while still bounding actual recursion.
#[stacksafe::stacksafe]
pub fn eval_with_budget(
    env: Rc<RefCell<Env>>,
    form: &LispValue,
    budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    budget.tick()?;
    let track_depth = matches!(form, LispValue::List(_));
    if track_depth {
        budget.enter()?;
    }
    let result = eval_inner(env, form, budget);
    if track_depth {
        budget.exit();
    }
    let value = result?;
    if let LispValue::Float(number) = &value {
        finite_number(*number, "evaluation")?;
    }
    Ok(value)
}

fn eval_inner(
    env: Rc<RefCell<Env>>,
    form: &LispValue,
    budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    match form {
        LispValue::Nil
        | LispValue::Bool(_)
        | LispValue::Int(_)
        | LispValue::Float(_)
        | LispValue::String(_) => Ok(form.clone()),

        LispValue::Symbol(s) => budget
            .lookup(&env.borrow(), s)?
            .ok_or_else(|| LispError::UnboundSymbol(s.to_string())),

        LispValue::List(list) => {
            let items = budget.collect_list(list)?;
            if items.is_empty() || list.is_nil() {
                return Ok(LispValue::Nil);
            }
            let head = &items[0];
            if let LispValue::Symbol(name) = head {
                return eval_special_form(name, &items[1..], env, budget);
            }
            let func = eval_with_budget(env.clone(), head, budget)?;
            let args: Result<Vec<LispValue>, LispError> = items[1..]
                .iter()
                .map(|a| eval_with_budget(env.clone(), a, budget))
                .collect();
            apply(func, &args?, env, budget)
        }

        LispValue::Lambda { .. } | LispValue::NativeFunc(_) => Ok(form.clone()),
    }
}

fn eval_special_form(
    name: &str,
    args: &[LispValue],
    env: Rc<RefCell<Env>>,
    budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    match name {
        "quote" => {
            if args.len() != 1 {
                return Err(LispError::Arity("quote expects 1 arg".into()));
            }
            Ok(args[0].clone())
        }
        "if" => {
            if args.len() < 2 || args.len() > 3 {
                return Err(LispError::Arity("if expects 2-3 args".into()));
            }
            let cond = eval_with_budget(env.clone(), &args[0], budget)?;
            if is_truthy(&cond) {
                eval_with_budget(env, &args[1], budget)
            } else if args.len() == 3 {
                eval_with_budget(env, &args[2], budget)
            } else {
                Ok(LispValue::Nil)
            }
        }
        "let" => {
            if args.len() != 2 {
                return Err(LispError::Arity("let expects (bindings body)".into()));
            }
            let bindings = match &args[0] {
                LispValue::List(b) => budget.collect_list(b)?,
                _ => return Err(LispError::Runtime("let bindings must be a list".into())),
            };
            let child_env = budget.new_scope(Env::child(env))?;
            for binding in bindings {
                let pair = match &binding {
                    LispValue::List(p) => budget.collect_list(p)?,
                    _ => return Err(LispError::Runtime("let binding must be a list".into())),
                };
                if pair.len() != 2 {
                    return Err(LispError::Arity("let binding must be (name value)".into()));
                }
                let name = match &pair[0] {
                    LispValue::Symbol(s) => s.to_string(),
                    _ => {
                        return Err(LispError::Runtime(
                            "let binding name must be a symbol".into(),
                        ));
                    }
                };
                let value = eval_with_budget(child_env.clone(), &pair[1], budget)?;
                child_env.borrow_mut().define(name, value);
            }
            eval_with_budget(child_env, &args[1], budget)
        }
        "lambda" => {
            if args.len() != 2 {
                return Err(LispError::Arity("lambda expects (params body)".into()));
            }
            let params: Vec<Rc<str>> = match &args[0] {
                LispValue::List(p) => budget
                    .collect_list(p)?
                    .iter()
                    .map(|v| {
                        budget.check_cancelled()?;
                        match v {
                            LispValue::Symbol(s) => Ok(Rc::clone(s)),
                            _ => Err(LispError::Runtime("lambda param must be a symbol".into())),
                        }
                    })
                    .collect::<Result<_, _>>()?,
                _ => return Err(LispError::Runtime("lambda params must be a list".into())),
            };
            Ok(LispValue::Lambda {
                params: Rc::from(params),
                body: Rc::new(args[1].clone()),
                env,
            })
        }
        "define" => {
            if args.len() != 2 {
                return Err(LispError::Arity("define expects (name value)".into()));
            }
            let name = match &args[0] {
                LispValue::Symbol(s) => s.to_string(),
                _ => return Err(LispError::Runtime("define name must be a symbol".into())),
            };
            let value = eval_with_budget(env.clone(), &args[1], budget)?;
            env.borrow_mut().define(name, value);
            Ok(LispValue::Nil)
        }
        "begin" => {
            let mut result = LispValue::Nil;
            for form in args {
                result = eval_with_budget(env.clone(), form, budget)?;
            }
            Ok(result)
        }
        "and" => {
            let mut result = LispValue::Bool(true);
            for form in args {
                result = eval_with_budget(env.clone(), form, budget)?;
                if !is_truthy(&result) {
                    return Ok(LispValue::Bool(false));
                }
            }
            Ok(result)
        }
        "or" => {
            for form in args {
                let result = eval_with_budget(env.clone(), form, budget)?;
                if is_truthy(&result) {
                    return Ok(result);
                }
            }
            Ok(LispValue::Bool(false))
        }
        "not" => {
            if args.len() != 1 {
                return Err(LispError::Arity("not expects 1 arg".into()));
            }
            let v = eval_with_budget(env, &args[0], budget)?;
            Ok(LispValue::Bool(!is_truthy(&v)))
        }
        // `cond` — multi-clause conditional. Each clause is (test body...);
        // the first clause whose test is truthy has its body evaluated and
        // the result returned. A clause whose test is the symbol `t` (or the
        // literal `true`) is always taken — the standard default-clause idiom.
        // If no clause matches, returns Nil.
        //
        // Form: (cond (test1 body1...) (test2 body2...) ... (t default...))
        // This is the standard Lisp `cond`; it desugars to nested `if` but is
        // far more readable for multi-branch verdict dispatch (e.g. skill
        // convergence checks).
        "cond" => {
            for (index, clause) in args.iter().enumerate() {
                // Empty clauses skip collection/evaluation work checkpoints.
                check_cancellation(budget.cancellation.as_deref(), "cond", index)?;
                let clause_items = match clause {
                    LispValue::List(cl) => budget.collect_list(cl)?,
                    _ => {
                        return Err(LispError::Runtime("cond clause must be a list".into()));
                    }
                };
                if clause_items.is_empty() {
                    continue;
                }
                let test = eval_with_budget(env.clone(), &clause_items[0], budget)?;
                if is_truthy(&test) {
                    let mut result = LispValue::Nil;
                    for body_form in &clause_items[1..] {
                        result = eval_with_budget(env.clone(), body_form, budget)?;
                    }
                    return Ok(result);
                }
            }
            Ok(LispValue::Nil)
        }
        _ => {
            let func = budget
                .lookup(&env.borrow(), name)?
                .ok_or_else(|| LispError::UnboundSymbol(name.to_string()))?;
            let args_eval: Result<Vec<LispValue>, LispError> = args
                .iter()
                .map(|a| eval_with_budget(env.clone(), a, budget))
                .collect();
            apply(func, &args_eval?, env, budget)
        }
    }
}

fn apply(
    func: LispValue,
    args: &[LispValue],
    env: Rc<RefCell<Env>>,
    budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    match func {
        LispValue::NativeFunc(f) => {
            charge_native_arguments(args, budget)?;
            check_cancellation(budget.cancellation.as_deref(), "native-before", 0)?;
            let result = f(&env, args, budget);
            check_cancellation(budget.cancellation.as_deref(), "native-after", 0)?;
            result
        }
        LispValue::Lambda {
            params,
            body,
            env: closure_env,
        } => {
            if args.len() != params.len() {
                return Err(LispError::Arity(format!(
                    "lambda expected {} args, got {}",
                    params.len(),
                    args.len()
                )));
            }
            let call_env = budget.new_scope(Env::child(closure_env))?;
            for (param, arg) in params.iter().zip(args.iter()) {
                budget.check_cancelled()?;
                call_env.borrow_mut().define(param.to_string(), arg.clone());
            }
            eval_with_budget(call_env, &body, budget)
        }
        _ => Err(LispError::TypeError {
            expected: "callable".into(),
            actual: type_of(&func),
        }),
    }
}

fn is_truthy(v: &LispValue) -> bool {
    match v {
        LispValue::Nil => false,
        LispValue::Bool(b) => *b,
        _ => true,
    }
}

fn type_of(v: &LispValue) -> String {
    match v {
        LispValue::Nil => "nil".into(),
        LispValue::Bool(_) => "boolean".into(),
        LispValue::Int(_) => "int".into(),
        LispValue::Float(_) => "float".into(),
        LispValue::String(_) => "string".into(),
        LispValue::Symbol(_) => "symbol".into(),
        LispValue::List(_) => "list".into(),
        LispValue::Lambda { .. } => "lambda".into(),
        LispValue::NativeFunc(_) => "native-function".into(),
    }
}

// ── Built-in functions ──────────────────────────────────────────────────────

fn default_builtins() -> Vec<(&'static str, NativeFn)> {
    vec![
        ("+", add),
        ("-", sub),
        ("*", mul),
        ("/", div),
        ("=", num_eq),
        ("!=", num_ne),
        ("<", lt),
        ("<=", le),
        (">", gt),
        (">=", ge),
        ("car", car),
        ("cdr", cdr),
        ("cons", cons),
        ("list", list_fn),
        ("length", length),
        ("nth", nth),
        ("reverse", reverse),
        ("is_null", is_null),
        ("numberp", numberp),
        ("listp", listp),
        // String predicate. (stringp x) returns true iff x is a String —
        // the string counterpart of numberp/listp (added lisp-repair L2;
        // forms previously guarded string fields with (not (listp x)),
        // which also passes for numbers and booleans).
        ("stringp", stringp),
        // ASCII name charset. (ascii-name-ok s) returns true iff s is
        // non-empty and every character is an ASCII lowercase letter, digit,
        // or hyphen. Shape (leading/trailing/repeated hyphens), length,
        // reserved prefixes and uniqueness stay with the caller. This is an
        // allowlist predicate for skill-name validation; it replaces the
        // shell-interpolated blacklist producer that could execute a crafted
        // name and could not distinguish locale-collated non-ASCII letters.
        ("ascii-name-ok", ascii_name_ok_fn),
        ("assoc", assoc_fn),
        ("assoc!", assoc_strict_fn),
        // List concatenation. (append l1 l2 ...) joins multiple lists.
        // Nil arguments are treated as empty lists. Non-list, non-nil args
        // error. This is the standard Lisp `append` — it does NOT cons the
        // last arg as a tail (that's `append!` in some dialects); all args
        // must be lists.
        ("append", append_fn),
        // String equality. (string= a b) returns true iff both args are
        // strings with equal content. Distinct from `=` which is numeric-only.
        // This is the primary way to compare string values from JSON fields.
        ("string=", string_eq_fn),
        // String concatenation. (concat s1 s2 ...) joins multiple strings.
        // Non-string args error. Use this to build defect labels from field
        // names (e.g. (concat "missing_" key)).
        ("concat", concat_fn),
        // Substring containment. (string-contains needle haystack) returns
        // true iff needle is a non-empty substring of haystack. Arg order
        // follows assoc/member: searched-for first, searched-in second.
        // An empty needle errors — in citation verification an empty needle
        // would verify anything, and a check that fires on correct output is
        // worse than no check.
        ("string-contains", string_contains_fn),
        // Prefix/suffix checks. (starts-with prefix subject) and
        // (ends-with suffix subject) — needle-first like string-contains,
        // but no length guard: a prefix/suffix longer than the subject is a
        // legitimate false (the check is directional). Empty prefix/suffix
        // errors (the string-contains precedent).
        ("starts-with", starts_with_fn),
        ("ends-with", ends_with_fn),
        // Absolute value. (abs x) returns the magnitude of a numeric arg.
        // Used by convergence-gap forms that need a symmetric delta.
        ("abs", abs_fn),
        // Square root. (sqrt x) returns the principal root of a numeric arg.
        // Used by marker-space hypotenuse computations (eqm Improve step 6).
        // Returns a Float.
        ("sqrt", sqrt_fn),
        // Numeric extrema. (max x ...) / (min x ...) return the largest /
        // smallest argument unchanged (Int stays Int). Replaces hand-written
        // `(if (< a b) a b)` clamps in skill forms. Zero args is an arity
        // error; a non-number is a type error.
        ("max", max_fn),
        ("min", min_fn),
        // Generic equality. (eq a b) returns true iff a and b are structurally
        // equal (with controlled list traversal). This is the value-equality
        // counterpart to `=` (numeric) and `string=` (string-only). Distinct
        // from `=` because `=` errors on non-numbers; `eq` accepts any value
        // type and returns false for mismatched types. Used by `cond` clauses
        // comparing string verdicts.
        ("eq", eq_fn),
        // List membership. (member x list) returns true iff x is structurally
        // equal to an element of `list`. Nil list returns false.
        ("member", member_fn),
        // Boundary admissibility. (boundary-ok prefix value) returns true iff
        // value begins with prefix and the first character after the prefix is
        // printable non-whitespace — the closed-allowlist character-class
        // check the dialect lacked (nth 0 is a type error on a string).
        // Replaces the per-form blocklist of space/tab/newline, which could
        // not enumerate Unicode whitespace and passed CR, VT, FF, NBSP and
        // ZWSP (lisp-repair L4, live 2026-10-18). An empty prefix checks the
        // value's first character; a value equal to the prefix is false; a
        // non-string is a type error.
        ("boundary-ok", boundary_ok_fn),
    ]
}

fn finite_number(value: f64, operation: &str) -> Result<f64, LispError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(LispError::Runtime(format!(
            "non-finite number {value} in {operation}; use finite operands and a result within f64 range"
        )))
    }
}

fn as_f64(v: &LispValue, operation: &str) -> Result<f64, LispError> {
    match v {
        LispValue::Int(i) => {
            // Binary64 has 53 significant bits. Bits discarded above that
            // precision must all be zero; unsigned_abs also handles i64::MIN.
            let magnitude = i.unsigned_abs();
            let discarded =
                (u64::BITS - magnitude.leading_zeros()).saturating_sub(f64::MANTISSA_DIGITS);
            if magnitude.trailing_zeros() < discarded {
                return Err(LispError::Runtime(format!(
                    "integer {i} in {operation} cannot be represented exactly as f64; keep integer-only operations or use an exactly representable operand"
                )));
            }
            Ok(*i as f64)
        }
        LispValue::Float(f) => finite_number(*f, operation),
        _ => Err(LispError::TypeError {
            expected: "number".into(),
            actual: type_of(v),
        }),
    }
}

fn as_list(v: &LispValue) -> Result<Rc<List>, LispError> {
    match v {
        LispValue::List(l) => Ok(l.clone()),
        LispValue::Nil => Ok(List::nil()),
        _ => Err(LispError::TypeError {
            expected: "list".into(),
            actual: type_of(v),
        }),
    }
}

fn all_integers(args: &[LispValue], budget: &EvalBudget) -> Result<bool, LispError> {
    for arg in args {
        budget.check_cancelled()?;
        if !matches!(arg, LispValue::Int(_)) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Choose the numeric path before accumulating: a later Float must not make
/// a mixed operation overflow an otherwise irrelevant integer prefix.
fn arithmetic_fold(
    name: &str,
    initial: &LispValue,
    args: &[LispValue],
    integer_op: fn(i64, i64) -> Option<i64>,
    float_op: fn(f64, f64) -> f64,
    budget: &EvalBudget,
) -> Result<LispValue, LispError> {
    if let LispValue::Int(initial) = initial
        && all_integers(args, budget)?
    {
        let mut acc = *initial;
        for arg in args {
            budget.check_cancelled()?;
            if let LispValue::Int(value) = arg {
                acc = integer_op(acc, *value).ok_or_else(|| {
                    LispError::Runtime(format!(
                        "integer overflow in {name}: {acc} {name} {value} exceeds i64"
                    ))
                })?;
            }
        }
        return Ok(LispValue::Int(acc));
    }
    let mut acc = as_f64(initial, name)?;
    // Validate every operand before folding, preserving error precedence when
    // an early operation would overflow but a later operand is invalid.
    for arg in args {
        budget.check_cancelled()?;
        as_f64(arg, name)?;
    }
    for arg in args {
        budget.check_cancelled()?;
        acc = finite_number(float_op(acc, as_f64(arg, name)?), name)?;
    }
    Ok(LispValue::Float(acc))
}

fn add(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    arithmetic_fold(
        "+",
        &LispValue::Int(0),
        args,
        i64::checked_add,
        |a, b| a + b,
        budget,
    )
}

fn sub(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    let Some((first, rest)) = args.split_first() else {
        return Err(LispError::Arity("- expects at least 1 arg".into()));
    };
    if rest.is_empty() {
        return match first {
            LispValue::Int(i) => Ok(LispValue::Int(i.checked_neg().ok_or_else(|| {
                LispError::Runtime(format!("integer overflow in -: -{i} exceeds i64"))
            })?)),
            LispValue::Float(f) => Ok(LispValue::Float(-finite_number(*f, "-")?)),
            other => Err(LispError::TypeError {
                expected: "number".into(),
                actual: type_of(other),
            }),
        };
    }
    arithmetic_fold("-", first, rest, i64::checked_sub, |a, b| a - b, budget)
}

fn mul(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    arithmetic_fold(
        "*",
        &LispValue::Int(1),
        args,
        i64::checked_mul,
        |a, b| a * b,
        budget,
    )
}

fn div(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    if args.is_empty() {
        return Err(LispError::Arity("/ expects at least 1 arg".into()));
    }
    let mut acc = as_f64(&args[0], "/")?;
    for a in &args[1..] {
        budget.check_cancelled()?;
        let f = as_f64(a, "/")?;
        if f == 0.0 {
            return Err(LispError::Runtime("division by zero".into()));
        }
        acc = finite_number(acc / f, "/")?;
    }
    Ok(LispValue::Float(acc))
}

fn num_eq(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    compare_chain("=", args, |a, b| a == b, |a, b| a == b, budget)
}

fn num_ne(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    compare_chain("!=", args, |a, b| a != b, |a, b| a != b, budget)
}

/// Comparison helper for every numeric comparator (=, !=, <, <=, >, >=):
/// when every arg is an Int, compare as exact i64 — the f64 coercion lost
/// every integer above 2^53 ((= 2^53+1 2^53) silently returned true;
/// lisp-repair L2, pinned in the agent emission matrix). Otherwise fall
/// back to finite f64 with exact integer promotion and type errors
/// PROPAGATED — a non-number anywhere is a type error, never a silent false
/// (the former `.ok()` swallow made
/// (= 1 "x") silently false). Comparison runs over adjacent pairs, the
/// documented 3+ arg contract for every numeric comparator.
fn compare_chain(
    name: &str,
    args: &[LispValue],
    ord: fn(i64, i64) -> bool,
    ford: fn(f64, f64) -> bool,
    budget: &EvalBudget,
) -> Result<LispValue, LispError> {
    if args.len() < 2 {
        return Err(LispError::Arity(format!("{name} expects at least 2 args")));
    }
    if all_integers(args, budget)? {
        for pair in args.windows(2) {
            budget.check_cancelled()?;
            if !matches!(pair, [LispValue::Int(a), LispValue::Int(b)] if ord(*a, *b)) {
                return Ok(LispValue::Bool(false));
            }
        }
        return Ok(LispValue::Bool(true));
    }
    let mut previous = as_f64(&args[0], name)?;
    let mut result = true;
    // A false comparison must not hide an invalid later operand.
    for arg in &args[1..] {
        budget.check_cancelled()?;
        let current = as_f64(arg, name)?;
        result &= ford(previous, current);
        previous = current;
    }
    Ok(LispValue::Bool(result))
}

fn lt(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    compare_chain("<", args, |a, b| a < b, |a, b| a < b, budget)
}

fn le(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    compare_chain("<=", args, |a, b| a <= b, |a, b| a <= b, budget)
}

fn gt(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    compare_chain(">", args, |a, b| a > b, |a, b| a > b, budget)
}

fn ge(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    compare_chain(">=", args, |a, b| a >= b, |a, b| a >= b, budget)
}

fn car(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    _budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    if args.len() != 1 {
        return Err(LispError::Arity("car expects 1 arg".into()));
    }
    let list = as_list(&args[0])?;
    if list.is_nil() {
        return Ok(LispValue::Nil);
    }
    Ok(list.head.clone())
}

fn cdr(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    _budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    if args.len() != 1 {
        return Err(LispError::Arity("cdr expects 1 arg".into()));
    }
    let list = as_list(&args[0])?;
    Ok(match &list.tail {
        Some(tail) => LispValue::List(tail.clone()),
        None => LispValue::List(List::nil()),
    })
}

fn cons(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    _budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    if args.len() != 2 {
        return Err(LispError::Arity("cons expects 2 args".into()));
    }
    let tail = as_list(&args[1])?;
    if tail.len() >= MAX_LIST_ELEMENTS {
        return Err(LispError::Runtime(format!(
            "list length {} exceeds MAX_LIST_ELEMENTS ({MAX_LIST_ELEMENTS})",
            tail.len().saturating_add(1)
        )));
    }
    Ok(LispValue::List(List::cons(args[0].clone(), tail)))
}

fn list_fn(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    let mut items = Vec::with_capacity(args.len());
    for arg in args {
        budget.check_cancelled()?;
        items.push(arg.clone());
    }
    Ok(LispValue::List(budget.make_list(items)?))
}

fn length(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    if args.len() != 1 {
        return Err(LispError::Arity("length expects 1 arg".into()));
    }
    match &args[0] {
        // Traversal charges (lisp-repair L3): one step per spine node or
        // UTF-8 byte, charged here rather than at argument pass. Cancellation
        // also checks each visited node/scalar without consuming extra steps.
        LispValue::List(l) => {
            let mut count = 0;
            for _ in l.iter() {
                budget.check_cancelled()?;
                count += 1;
            }
            budget.charge(count)?;
            Ok(LispValue::Int(count as i64))
        }
        LispValue::Nil => Ok(LispValue::Int(0)),
        LispValue::String(s) => {
            budget.charge(s.len())?;
            let mut count = 0;
            for character in s.chars() {
                check_cancellation(
                    budget.cancellation.as_deref(),
                    "string-length",
                    character.len_utf8(),
                )?;
                count += 1;
            }
            Ok(LispValue::Int(count))
        }
        _ => Err(LispError::TypeError {
            expected: "list/string".into(),
            actual: type_of(&args[0]),
        }),
    }
}

fn nth(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    if args.len() != 2 {
        return Err(LispError::Arity("nth expects 2 args".into()));
    }
    let idx = match &args[0] {
        LispValue::Int(i) if *i < 0 => {
            return Err(LispError::Runtime(format!(
                "nth: negative index {i} — indices are 0-based non-negative integers; use (- (length list) 1) for the last element"
            )));
        }
        LispValue::Int(i) => *i as usize,
        _ => {
            return Err(LispError::TypeError {
                expected: "int".into(),
                actual: type_of(&args[0]),
            });
        }
    };
    let list = as_list(&args[1])?;
    // to_vec clones the spine and every string head — charge that walk
    // before cloning (lisp-repair L3: traversal pays, not argument pass).
    charge_list_spine(&list, budget)?;
    let items = budget.collect_list(&list)?;
    Ok(if idx >= items.len() {
        LispValue::Nil
    } else {
        items[idx].clone()
    })
}

fn reverse(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    if args.len() != 1 {
        return Err(LispError::Arity("reverse expects 1 arg".into()));
    }
    // to_vec clones the spine and every string head; from_vec allocates a
    // new cons per element — charge the traversal before doing it
    // (lisp-repair L3).
    let list = as_list(&args[0])?;
    charge_list_spine(&list, budget)?;
    let mut items = budget.collect_list(&list)?;
    items.reverse();
    Ok(LispValue::List(budget.make_list(items)?))
}

fn is_null(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    _budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    if args.len() != 1 {
        return Err(LispError::Arity("is_null expects 1 arg".into()));
    }
    Ok(LispValue::Bool(match &args[0] {
        LispValue::Nil => true,
        LispValue::List(l) => l.is_nil(),
        _ => false,
    }))
}

/// Number predicate: `(numberp x)` returns true if x is an Int or Float.
fn numberp(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    _budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    if args.len() != 1 {
        return Err(LispError::Arity("numberp expects 1 arg".into()));
    }
    Ok(LispValue::Bool(matches!(
        args[0],
        LispValue::Int(_) | LispValue::Float(_)
    )))
}

/// String predicate: `(stringp x)` returns true if x is a String. The string
/// counterpart of `numberp`/`listp` — before it existed, forms guarded string
/// fields with `(not (listp x))`, which also passes for numbers and booleans
/// (the skill audit hit this; added lisp-repair L2).
fn stringp(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    _budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    if args.len() != 1 {
        return Err(LispError::Arity("stringp expects 1 arg".into()));
    }
    Ok(LispValue::Bool(matches!(args[0], LispValue::String(_))))
}
/// ASCII name charset: `(ascii-name-ok s)` is true iff `s` is non-empty and
/// every byte is `a-z`, `0-9`, or `-`. It deliberately does not decide name
/// shape (leading/trailing/repeated hyphens), length, reserved prefixes, or
/// uniqueness — those are the caller's contract. Non-string input is a
/// `TypeError`; a byte traversal is charged like other string scans.
fn ascii_name_ok_fn(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    if args.len() != 1 {
        return Err(LispError::Arity("ascii-name-ok expects 1 arg".into()));
    }
    let value = match &args[0] {
        LispValue::String(value) => value,
        other => {
            return Err(LispError::TypeError {
                expected: "string".into(),
                actual: type_of(other),
            });
        }
    };
    budget.charge(value.len())?;
    Ok(LispValue::Bool(
        !value.is_empty()
            && value
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'),
    ))
}
/// List predicate: `(listp x)` returns true if x is a List or Nil.
/// Used to guard `assoc` against non-list inputs (e.g., when a prior step
/// returns a boolean instead of a JSON object).
fn listp(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    _budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    if args.len() != 1 {
        return Err(LispError::Arity("listp expects 1 arg".into()));
    }
    Ok(LispValue::Bool(matches!(
        args[0],
        LispValue::List(_) | LispValue::Nil
    )))
}

/// Association list lookup: `(assoc key alist)` returns the value associated
/// with `key` in the association list, or nil if not found. JSON objects
/// are converted to association lists at the `from_json` boundary, so this
/// is the primary way to access JSON object fields from Lisp.
///
/// Defensive-access contract: a NON-LIST `alist` (string, number, boolean)
/// returns nil rather than erroring. This is deliberate. The manifest fleet
/// has 36 lisp.eval call sites (lisp-repair L0 count: 21 `.agents/skills/`,
/// 15 `kask/`) that pass `step_N_result` (an LLM step's
/// output) directly to `assoc`, and LLM steps emit prose / markdown-wrapped
/// JSON that parses as a JSON string at the env boundary. Erroring with
/// "type error: expected list, got string" crashed whole cascades (the
/// essentialist and idiomatic-lisp outages); nil flows into the forms'
/// existing `is_null` guards, which read it as the documented stable-0
/// default. Explicit `listp` guards in manifests remain valid — they document
/// intent — but are no longer load-bearing.
fn assoc_fn(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    if args.len() != 2 {
        return Err(LispError::Arity("assoc expects 2 args".into()));
    }
    let key = &args[0];
    let alist = match &args[1] {
        // String values from LLM prose outputs degrade to Nil so existing
        // `is_null` guards work; primitive non-string scalars (Int/Float/Bool)
        // are rejected as type errors (operator ruling 2026-10-14, R-3).
        LispValue::String(_) => return Ok(LispValue::Nil),
        other => as_list(other)?,
    };
    lookup_alist(key, &alist, budget).map(|found| found.unwrap_or(LispValue::Nil))
}

/// Strict association-list lookup: `(assoc! key alist)` returns the value
/// associated with `key`, or errors naming `key` and the sorted list of
/// available keys in `alist` when absent (operator ruling 2026-10-14, R-3).
fn assoc_strict_fn(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    if args.len() != 2 {
        return Err(LispError::Arity("assoc! expects 2 args".into()));
    }
    let key = &args[0];
    let alist = as_list(&args[1])?;
    if let Some(value) = lookup_alist(key, &alist, budget)? {
        return Ok(value);
    }
    let mut available_keys = Vec::new();
    let mut cursor = Some(alist.as_ref());
    while let Some(node) = cursor {
        if node.is_nil() {
            break;
        }
        budget.check_cancelled()?;
        cursor = node.tail.as_deref();
        if let LispValue::List(pair) = &node.head {
            if let Some(value) = pair.tail.as_deref() {
                if !value.is_nil() && value.tail.as_deref().is_none_or(List::is_nil) {
                    if let LispValue::String(k) | LispValue::Symbol(k) = &pair.head {
                        available_keys.push(k.to_string());
                    }
                }
            }
        }
    }
    budget.check_cancelled()?;
    available_keys.sort();
    available_keys.dedup();
    budget.check_cancelled()?;
    let key_display = match key {
        LispValue::String(s) => format!("{s:?}"),
        LispValue::Symbol(s) => s.to_string(),
        LispValue::Lambda { .. } => "<lambda>".into(),
        LispValue::NativeFunc(_) => "<native-function>".into(),
        LispValue::List(_) => {
            // Raw Debug follows captured environments and can cycle. Project
            // only charged data, never a callable's environment, for this error.
            charge_value(key, budget, 0)?;
            charge_output_layout(key, budget, 0)?;
            let projected = to_json(key);
            budget.check_cancelled()?;
            let display = format!("{projected:?}");
            budget.check_cancelled()?;
            display
        }
        other => format!("{other:?}"),
    };
    let message =
        format!("assoc!: key {key_display} not found — available keys: {available_keys:?}");
    budget.check_cancelled()?;
    Err(LispError::Runtime(message))
}

fn lookup_alist(
    key: &LispValue,
    alist: &Rc<List>,
    budget: &mut EvalBudget,
) -> Result<Option<LispValue>, LispError> {
    let mut cursor = Some(alist.as_ref());
    while let Some(node) = cursor {
        if node.is_nil() {
            break;
        }
        budget.check_cancelled()?;
        cursor = node.tail.as_deref();
        if let LispValue::List(pair) = &node.head {
            let Some(value) = pair.tail.as_deref() else {
                continue;
            };
            // Reject malformed candidates without cloning or walking their tail.
            if value.is_nil() || !value.tail.as_deref().is_none_or(List::is_nil) {
                continue;
            }
            charge_value(&pair.head, budget, 0)?;
            charge_value(key, budget, 0)?;
            if equal_with_budget(&pair.head, key, budget)? {
                if let LispValue::String(text) | LispValue::Symbol(text) = &value.head {
                    budget.charge(text.len())?;
                }
                return Ok(Some(value.head.clone()));
            }
        }
    }
    Ok(None)
}

/// List concatenation: `(append l1 l2 ...)` joins multiple lists into one.
/// Nil arguments are treated as empty lists. Non-list, non-nil args error.
/// Returns nil if all args are nil/empty.
fn append_fn(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    let mut combined: Vec<LispValue> = Vec::new();
    for arg in args {
        budget.check_cancelled()?;
        match arg {
            // to_vec clones the spine and every string head; from_vec
            // allocates a new cons per output element — charge per input
            // before extending (lisp-repair L3: traversal pays, not
            // argument pass).
            LispValue::List(l) => {
                let next_len = combined.len().saturating_add(l.len());
                if next_len > MAX_LIST_ELEMENTS {
                    return Err(LispError::Runtime(format!(
                        "list length {next_len} exceeds MAX_LIST_ELEMENTS ({MAX_LIST_ELEMENTS})"
                    )));
                }
                charge_list_spine(l, budget)?;
                for value in l.iter() {
                    budget.check_cancelled()?;
                    combined.push(value.clone());
                }
            }
            LispValue::Nil => {}
            _ => {
                return Err(LispError::TypeError {
                    expected: "list".into(),
                    actual: type_of(arg),
                });
            }
        }
    }
    Ok(LispValue::List(budget.make_list(combined)?))
}

/// String equality: `(string= a b)` returns true iff both args are strings
/// with equal content. `Nil` (from nullable JSON fields or absent `assoc`
/// keys) evaluates to false; non-string scalars/lists (`Int`, `Float`,
/// `Bool`, `List`) error with `TypeError` (operator ruling 2026-10-14, R-2).
fn string_eq_fn(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    _budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    if args.len() != 2 {
        return Err(LispError::Arity("string= expects 2 args".into()));
    }
    match (&args[0], &args[1]) {
        (LispValue::String(a), LispValue::String(b)) => Ok(LispValue::Bool(a == b)),
        (LispValue::Nil, LispValue::String(_))
        | (LispValue::String(_), LispValue::Nil)
        | (LispValue::Nil, LispValue::Nil) => Ok(LispValue::Bool(false)),
        (LispValue::String(_) | LispValue::Nil, other) | (other, _) => Err(LispError::TypeError {
            expected: "string".into(),
            actual: type_of(other),
        }),
    }
}

/// String concatenation: `(concat s1 s2 ...)` joins multiple strings.
/// Non-string args error. Returns empty string if no args.
fn concat_fn(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    let mut total_bytes = 0usize;
    for arg in args {
        budget.check_cancelled()?;
        match arg {
            LispValue::String(s) => {
                total_bytes = total_bytes.saturating_add(s.len());
            }
            _ => {
                return Err(LispError::TypeError {
                    expected: "string".into(),
                    actual: type_of(arg),
                });
            }
        }
    }
    if total_bytes > MAX_VALUE_STRING_BYTES {
        return Err(LispError::Runtime(format!(
            "string byte length {total_bytes} exceeds MAX_VALUE_STRING_BYTES ({MAX_VALUE_STRING_BYTES})"
        )));
    }
    budget.charge(total_bytes / 64)?;
    let mut combined = String::with_capacity(total_bytes);
    for arg in args {
        budget.check_cancelled()?;
        if let LispValue::String(s) = arg {
            combined.push_str(s);
        }
    }
    Ok(LispValue::String(Rc::from(combined)))
}

/// Needle-first string-pair extraction for the verbatim substring checks:
/// arity 2 with both args strings, type errors naming the expected type.
/// Needle-first follows `assoc`/`member` (searched-for first, searched-in
/// second); per-check guards (empty needle, length) stay at the call site.
fn string_pair<'a>(name: &str, args: &'a [LispValue]) -> Result<(&'a str, &'a str), LispError> {
    if args.len() != 2 {
        return Err(LispError::Arity(format!("{name} expects 2 args")));
    }
    let needle = match &args[0] {
        LispValue::String(s) => s,
        other => {
            return Err(LispError::TypeError {
                expected: "string".into(),
                actual: type_of(other),
            });
        }
    };
    let subject = match &args[1] {
        LispValue::String(s) => s,
        other => {
            return Err(LispError::TypeError {
                expected: "string".into(),
                actual: type_of(other),
            });
        }
    };
    Ok((needle, subject))
}

/// Substring containment: `(string-contains needle haystack)` returns true
/// iff `needle` is a non-empty substring of `haystack`. Arg order follows
/// `assoc`/`member` (searched-for first, searched-in second). An empty
/// needle errors rather than returning true — in citation verification an
/// empty needle would verify anything, and a check that fires on correct
/// output is worse than no check. A needle longer than the haystack also
/// errors naming the probable reversal — a longer needle can never be a
/// substring, and the silent false of a reversed call hid a 20-quote
/// verification failure (2026-09-28).
fn string_contains_fn(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    _budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    let (needle, haystack) = string_pair("string-contains", args)?;
    if needle.is_empty() {
        return Err(LispError::Runtime(
            "string-contains: needle must be a non-empty string".into(),
        ));
    }
    if needle.len() > haystack.len() {
        return Err(LispError::Runtime(format!(
            "string-contains: needle ({} bytes) is longer than haystack ({} bytes) — arguments probably reversed; signature is (string-contains needle haystack), needle first",
            needle.len(),
            haystack.len()
        )));
    }
    Ok(LispValue::Bool(haystack.contains(needle)))
}

/// Prefix check: `(starts-with prefix subject)` returns true iff `subject`
/// begins with `prefix`. Arg order follows `string-contains` (searched-for
/// first, searched-in second). A prefix longer than the subject is a
/// legitimate false, not an error — unlike `string-contains` there is no
/// reversal ambiguity worth a length guard: the check is directional, and
/// the lexical-gate use case checks short prefixes against short verbatim
/// extracts where a guard would break the check. An empty prefix errors
/// rather than returning true — every string starts with the empty prefix,
/// and a check that fires on correct output is worse than no check (the
/// `string-contains` precedent).
fn starts_with_fn(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    _budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    let (prefix, subject) = string_pair("starts-with", args)?;
    if prefix.is_empty() {
        return Err(LispError::Runtime(
            "starts-with: prefix must be a non-empty string".into(),
        ));
    }
    Ok(LispValue::Bool(subject.starts_with(prefix)))
}

/// Suffix check: `(ends-with suffix subject)` returns true iff `subject`
/// ends with `suffix`. Same conventions as `starts-with`: needle-first,
/// no length guard (a suffix longer than the subject is a legitimate
/// false), empty suffix errors.
fn ends_with_fn(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    _budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    let (suffix, subject) = string_pair("ends-with", args)?;
    if suffix.is_empty() {
        return Err(LispError::Runtime(
            "ends-with: suffix must be a non-empty string".into(),
        ));
    }
    Ok(LispValue::Bool(subject.ends_with(suffix)))
}

/// Boundary check: `(boundary-ok prefix value)` returns true iff `value` is a
/// string beginning with `prefix` whose FIRST character AFTER the prefix is
/// admissible. It is the character-access primitive the dialect previously
/// lacked — `(nth 0 s)` is a type error on a string, so a form could not
/// inspect a single character, and without one there is no way to say "the
/// character that follows this label is real content".
///
/// The predicate is BOUNDARY-scoped on purpose. A value-wide "contains no
/// whitespace" test would reject legitimate multi-word values (`boundary:a
/// b`), and the invariant callers state is about what follows the label
/// prefix, not about the whole value.
///
/// The admissible class is a CLOSED ALLOWLIST, not a blocklist. A blocklist
/// of space/tab/newline is unfalsifiable by construction: it enumerates the
/// characters an author thought of, so any character it omits — a carriage
/// return, a vertical tab, a form feed, a no-break space, a zero-width
/// space — passes and masquerades as content (live 2026-10-18: all five of
/// those passed the VC-0 typed-reference predicate while the stated
/// invariant was "no leading whitespace"). Unicode's own whitespace
/// predicate is not a sufficient instrument either: `char::is_whitespace`
/// is true for NBSP and the ideographic space but FALSE for ZWSP, which is
/// invisible and therefore equally able to masquerade as content. The
/// allowlist closes the class: a character is admissible iff it is printable
/// non-whitespace (`!c.is_whitespace() && !c.is_control()`). `is_control()`
/// covers the whole Cc class (CR, VT, FF, NUL, DEL …); `is_whitespace()`
/// covers the Unicode White_Space set (LF, NBSP, ideographic space …).
/// Format characters (Cf: ZWSP, BOM, ZWJ, soft hyphen) are excluded
/// explicitly because a zero-width character is invisible — a value whose
/// first character renders as nothing cannot be shown to a human reviewer,
/// and evidence must be human-checkable.
///
/// An empty `prefix` is legitimate and checks the value's first character.
/// A `value` that is exactly `prefix` (nothing after it) is FALSE, not an
/// error — there is no character to inspect, and "no" is the real answer to
/// "does usable content follow the label". A non-string argument is a
/// `TypeError`. Unlike `string-contains` there is no reversal ambiguity
/// worth a guard: `prefix` is a short constant label and `value` is the
/// candidate, and a mismatched pair is a plain false.
fn boundary_ok_fn(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    let (prefix, value) = string_pair("boundary-ok", args)?;
    // Charging the prefix scan follows the L3 convention that traversal
    // pays where it happens (cf. `length`): strip_prefix walks prefix
    // bytes before the single-character inspection.
    budget.charge(prefix.len())?;
    Ok(LispValue::Bool(
        value
            .strip_prefix(prefix)
            .and_then(|rest| rest.chars().next())
            .is_some_and(admissible_leading_char),
    ))
}

/// The admissible-character predicate shared by `boundary-ok` and any future
/// character-class builtin. See `boundary_ok_fn` for why this is an
/// allowlist and why `is_control`/`is_whitespace` alone are insufficient.
fn admissible_leading_char(c: char) -> bool {
    !c.is_whitespace() && !c.is_control() && !is_invisible_format(c)
}

/// Format characters (Unicode general category Cf) that occupy no visible
/// width: zero-width space/joiner/non-joiner, BOM, soft hyphen, word
/// joiner, and the bidi embedding controls. Named explicitly because the
/// Rust standard library exposes no `is_format` predicate; the set is the
/// Cf characters a leading-position check can plausibly meet.
fn is_invisible_format(c: char) -> bool {
    matches!(
        c,
        '\u{00ad}'                  // soft hyphen
        | '\u{061c}'                // Arabic letter mark
        | '\u{180e}'                // Mongolian vowel separator
        | '\u{200b}'..='\u{200f}'   // ZWSP, ZWNJ, ZWJ, LRM, RLM
        | '\u{202a}'..='\u{202e}'   // bidi embedding/override
        | '\u{2060}'..='\u{2064}'   // word joiner, invisible operators
        | '\u{2066}'..='\u{2069}'   // bidi isolates
        | '\u{feff}'                // BOM / zero-width no-break space
    )
}

/// Absolute value: `(abs x)` returns the magnitude of a numeric arg.
/// Preserves Int vs Float: `(abs -3)` → `3` (Int), `(abs -3.5)` → `3.5` (Float).
fn abs_fn(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    _budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    if args.len() != 1 {
        return Err(LispError::Arity("abs expects 1 arg".into()));
    }
    match &args[0] {
        LispValue::Int(i) => Ok(LispValue::Int(
            // Checked, not wrapping: abs(i64::MIN) wrapped to a negative
            // value silently (lisp-repair L2).
            i.checked_abs().ok_or_else(|| {
                LispError::Runtime(format!("integer overflow in abs: |{i}| exceeds i64"))
            })?,
        )),
        LispValue::Float(f) => Ok(LispValue::Float(finite_number(*f, "abs")?.abs())),
        _ => Err(LispError::TypeError {
            expected: "number".into(),
            actual: type_of(&args[0]),
        }),
    }
}

/// Square root: `(sqrt x)` returns the principal root as a Float.
/// Negative input errors (no complex numbers). Used by marker-space
/// hypotenuse computations.
fn sqrt_fn(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    _budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    if args.len() != 1 {
        return Err(LispError::Arity("sqrt expects 1 arg".into()));
    }
    let f = as_f64(&args[0], "sqrt")?;
    if f < 0.0 {
        return Err(LispError::Runtime(format!("sqrt of negative number {f}")));
    }
    Ok(LispValue::Float(f.sqrt()))
}

/// Numeric extremum over one or more args: keeps the winning argument's own
/// representation (Int or Float). `prefer` decides whether a candidate
/// replaces the current best. Int-vs-Int comparisons are exact i64 (the
/// f64 coercion misordered integers above 2^53 — lisp-repair L2); mixed
/// numeric pairs compare as finite f64 only when both conversions are exact.
fn extremum(
    name: &str,
    args: &[LispValue],
    prefer: fn(f64, f64) -> bool,
    iprefer: fn(i64, i64) -> bool,
    budget: &EvalBudget,
) -> Result<LispValue, LispError> {
    let Some((first, rest)) = args.split_first() else {
        return Err(LispError::Arity(format!("{name} expects at least 1 arg")));
    };
    // Validate even a sole argument, without promoting an integer that never
    // participates in a mixed comparison.
    for arg in args {
        budget.check_cancelled()?;
        match arg {
            LispValue::Int(_) => {}
            LispValue::Float(value) => {
                finite_number(*value, name)?;
            }
            _ => {
                return Err(LispError::TypeError {
                    expected: "number".into(),
                    actual: type_of(arg),
                });
            }
        }
    }
    let mut best = first;
    for arg in rest {
        budget.check_cancelled()?;
        let wins = match (best, arg) {
            (LispValue::Int(b), LispValue::Int(a)) => iprefer(*a, *b),
            _ => prefer(as_f64(arg, name)?, as_f64(best, name)?),
        };
        if wins {
            best = arg;
        }
    }
    Ok(best.clone())
}

/// `(max x ...)` returns the largest numeric argument.
fn max_fn(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    extremum(
        "max",
        args,
        |candidate, best| candidate > best,
        |a, b| a > b,
        budget,
    )
}

/// `(min x ...)` returns the smallest numeric argument.
fn min_fn(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    extremum(
        "min",
        args,
        |candidate, best| candidate < best,
        |a, b| a < b,
        budget,
    )
}

// Stream list equality so controlled calls never enter the raw PartialEq
// traversal, which has no invocation budget. Scalar semantics stay identical.
#[stacksafe::stacksafe]
fn equal_with_budget(
    left: &LispValue,
    right: &LispValue,
    budget: &EvalBudget,
) -> Result<bool, LispError> {
    check_cancellation(budget.cancellation.as_deref(), "equality", 1)?;
    if let (LispValue::List(left), LispValue::List(right)) = (left, right) {
        let mut left = left.iter();
        let mut right = right.iter();
        loop {
            match (left.next(), right.next()) {
                (Some(left), Some(right)) => {
                    if !equal_with_budget(left, right, budget)? {
                        return Ok(false);
                    }
                }
                (None, None) => return Ok(true),
                _ => return Ok(false),
            }
        }
    }
    // Scalar equality uses std string comparison; the caller has already
    // charged both values. Lists never enter the raw recursive PartialEq path.
    let equal = left == right;
    budget.check_cancelled()?;
    Ok(equal)
}

/// Generic structural equality, type-sensitive and false for callables.
fn eq_fn(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    if args.len() != 2 {
        return Err(LispError::Arity("eq expects 2 args".into()));
    }
    charge_value(&args[0], budget, 0)?;
    charge_value(&args[1], budget, 0)?;
    Ok(LispValue::Bool(equal_with_budget(
        &args[0], &args[1], budget,
    )?))
}

/// List membership: `(member x list)` returns true iff `x` is structurally
/// equal to an element of `list`. Nil list returns false. Non-list second
/// arg errors. Used by the GORILLA maturity-blocks check.
fn member_fn(
    _env: &Rc<RefCell<Env>>,
    args: &[LispValue],
    budget: &mut EvalBudget,
) -> Result<LispValue, LispError> {
    if args.len() != 2 {
        return Err(LispError::Arity("member expects 2 args".into()));
    }
    let list = as_list(&args[1])?;
    if list.is_nil() {
        return Ok(LispValue::Bool(false));
    }
    for item in list.iter() {
        budget.check_cancelled()?;
        charge_value(&item, budget, 0)?;
        charge_value(&args[0], budget, 0)?;
        if equal_with_budget(item, &args[0], budget)? {
            return Ok(LispValue::Bool(true));
        }
    }
    Ok(LispValue::Bool(false))
}

/// Charge the cost of a `to_vec`-style traversal: one tick per spine node
/// plus the byte cost of string/symbol heads (which own their bytes; nested
/// lists are Rc-cloned cheaply and are charged by their own traversals).
/// This is the per-node walk the argument-passing charge used to perform on
/// every call — lisp-repair L3 moved it from every argument pass to the
/// builtins that actually traverse (`append`/`nth`/`reverse`). Deep
/// structural work (`eq`/`assoc`/`member`) keeps the recursive
/// `charge_value`, which is what those builtins actually do.
fn charge_list_spine(list: &Rc<List>, budget: &mut EvalBudget) -> Result<(), LispError> {
    let mut cursor = Some(list.as_ref());
    while let Some(node) = cursor {
        if node.is_nil() {
            break;
        }
        budget.tick()?;
        if let LispValue::String(text) | LispValue::Symbol(text) = &node.head {
            budget.charge(text.len())?;
        }
        cursor = node.tail.as_deref();
    }
    Ok(())
}

// Charge expansion, not just shared Rc nodes: a small DAG can serialize to an
// exponentially large JSON tree. Validation happens before recursive copying.
#[stacksafe::stacksafe]
fn charge_value(value: &LispValue, budget: &mut EvalBudget, depth: u64) -> Result<(), LispError> {
    if depth > budget.max_depth {
        return Err(LispError::DepthLimitExceeded(budget.max_depth));
    }
    check_cancellation(budget.cancellation.as_deref(), "value-traversal", 1)?;
    budget.tick()?;
    match value {
        LispValue::String(text) | LispValue::Symbol(text) => budget.charge(text.len())?,
        LispValue::Float(number) => {
            finite_number(*number, "sandbox result")?;
        }
        LispValue::List(list) => {
            let mut cursor = Some(list.as_ref());
            while let Some(node) = cursor {
                if node.is_nil() {
                    break;
                }
                charge_value(&node.head, budget, depth.saturating_add(1))?;
                cursor = node.tail.as_deref();
            }
        }
        _ => {}
    }
    Ok(())
}

#[stacksafe::stacksafe]
fn charge_json(value: &Value, budget: &mut EvalBudget, depth: u64) -> Result<(), LispError> {
    if depth > budget.max_depth {
        return Err(LispError::DepthLimitExceeded(budget.max_depth));
    }
    check_cancellation(budget.cancellation.as_deref(), "json-traversal", 1)?;
    budget.tick()?;
    match value {
        Value::String(text) => budget.charge(text.len())?,
        Value::Number(number) if number.as_i64().is_none() && number.as_u64().is_some() => {
            return Err(LispError::Runtime(format!(
                "JSON integer {number} is outside signed i64 range ({}..={})",
                i64::MIN,
                i64::MAX
            )));
        }
        Value::Array(values) => {
            if values.len() > MAX_LIST_ELEMENTS {
                return Err(LispError::Runtime(format!(
                    "list length {} exceeds MAX_LIST_ELEMENTS ({MAX_LIST_ELEMENTS})",
                    values.len()
                )));
            }
            for value in values {
                charge_json(value, budget, depth.saturating_add(1))?;
            }
        }
        Value::Object(values) => {
            if values.len() > MAX_LIST_ELEMENTS {
                return Err(LispError::Runtime(format!(
                    "list length {} exceeds MAX_LIST_ELEMENTS ({MAX_LIST_ELEMENTS})",
                    values.len()
                )));
            }
            for (key, value) in values {
                budget.charge(key.len().saturating_add(2))?;
                charge_json(value, budget, depth.saturating_add(2))?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Charge one tick per argument plus the byte cost of top-level string and
/// symbol arguments. List nodes are NOT re-charged here: every node is
/// charged once at creation (parse source bytes, `list`'s per-arg ticks, or
/// `charge_json` for env values), and the builtins that actually traverse
/// or clone a list charge it themselves (`assoc`/`member`/`eq` via
/// `charge_value`; `length`/`nth`/`reverse`/`append` per node). The former
/// per-node re-charge on EVERY argument pass made O(1) list ops (`is_null`,
/// `car`, `cdr`) cost O(len) per call — a 600-element walker paid 368,531
/// steps and exceeded the 100,000 default (lisp-repair L3; pinned by
/// `walker_step_cost_is_linear_and_fits_default_budget` and
/// `constant_time_list_ops_do_not_charge_per_node` in the test module).
fn charge_native_arguments(args: &[LispValue], budget: &mut EvalBudget) -> Result<(), LispError> {
    for value in args {
        budget.tick()?;
        if let LispValue::String(text) | LispValue::Symbol(text) = value {
            budget.charge(text.len())?;
        }
    }
    Ok(())
}

// serde_json's default reader allows 128 nested containers. Stay below that
// boundary so the ordinary Value returned to callers is safe to serialize/drop;
// raising evaluation depth must not raise this wire-format boundary.
const MAX_JSON_DEPTH: u64 = 128;

#[stacksafe::stacksafe]
fn charge_output_layout(
    value: &LispValue,
    budget: &mut EvalBudget,
    depth: u64,
) -> Result<(), LispError> {
    if depth >= MAX_JSON_DEPTH {
        return Err(LispError::OutputDepthLimitExceeded(MAX_JSON_DEPTH));
    }
    // Pretty-print indentation is work too, even when the value is a small DAG.
    budget.charge((depth as usize) * 2)?;
    if let LispValue::List(list) = value {
        let mut cursor = Some(list.as_ref());
        while let Some(node) = cursor {
            if node.is_nil() {
                break;
            }
            charge_output_layout(&node.head, budget, depth + 1)?;
            cursor = node.tail.as_deref();
        }
    }
    Ok(())
}

// ── JSON interop ────────────────────────────────────────────────────────────

/// Convert a `serde_json::Value` into a `LispValue`.
/// JSON objects become association lists: `{"a": 1, "b": 2}` → `(("a" . 1) ("b" . 2))`
#[stacksafe::stacksafe]
pub fn from_json(value: &Value) -> LispValue {
    match value {
        Value::Null => LispValue::Nil,
        Value::Bool(b) => LispValue::Bool(*b),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                LispValue::Int(i)
            } else if let Some(f) = n.as_f64() {
                LispValue::Float(f)
            } else {
                LispValue::Nil
            }
        }
        Value::String(s) => LispValue::String(Rc::from(s.as_str())),
        Value::Array(arr) => LispValue::List(List::from_vec(arr.iter().map(from_json).collect())),
        Value::Object(obj) => {
            // JSON objects become association lists — the classic Lisp structure.
            let pairs: Vec<LispValue> = obj
                .iter()
                .map(|(k, v)| {
                    LispValue::List(List::from_vec(vec![
                        LispValue::String(Rc::from(k.as_str())),
                        from_json(v),
                    ]))
                })
                .collect();
            LispValue::List(List::from_vec(pairs))
        }
    }
}

/// Convert a `LispValue` into a `serde_json::Value`.
///
/// Association lists (lists of 2-element lists with string keys) are converted
/// to JSON objects, so `(list (list "key" val) (list "key2" val2))` becomes
/// `{"key": val, "key2": val2}`. This is the natural round-trip for structured
/// data produced by lisp.eval compute steps — the alist is Lisp's native
/// key-value representation, and downstream Jinja2 templates expect JSON
/// objects for dot-path access.
#[stacksafe::stacksafe]
pub fn to_json(value: &LispValue) -> Value {
    match value {
        LispValue::Nil => Value::Null,
        LispValue::Bool(b) => Value::Bool(*b),
        LispValue::Int(i) => Value::Number((*i).into()),
        LispValue::Float(f) => serde_json::Number::from_f64(*f)
            .map(Value::Number)
            .unwrap_or(Value::Null),
        LispValue::String(s) => Value::String(s.to_string()),
        LispValue::Symbol(s) => Value::String(s.to_string()),
        LispValue::List(list) => {
            if list.is_nil() {
                return Value::Array(Vec::new());
            }
            let items = list.to_vec();
            if is_alist(&items) {
                let mut map = serde_json::Map::new();
                for pair in &items {
                    if let LispValue::List(pair_list) = pair {
                        let pair_items = pair_list.to_vec();
                        if pair_items.len() == 2 {
                            if let LispValue::String(key) = &pair_items[0] {
                                map.insert(key.to_string(), to_json(&pair_items[1]));
                            }
                        }
                    }
                }
                Value::Object(map)
            } else {
                Value::Array(items.iter().map(to_json).collect())
            }
        }
        LispValue::Lambda { .. } => Value::String("<lambda>".into()),
        LispValue::NativeFunc(_) => Value::String("<native-function>".into()),
    }
}

/// Check if a list of LispValues is an association list — every element is a
/// 2-element list whose first element is a string. An empty list is NOT an
/// alist (it stays as an empty JSON array to avoid ambiguity with an empty
/// object, which could mask missing data).
fn is_alist(items: &[LispValue]) -> bool {
    if items.is_empty() {
        return false;
    }
    items.iter().all(|item| {
        if let LispValue::List(pair) = item {
            let pair_items = pair.to_vec();
            pair_items.len() == 2 && matches!(pair_items[0], LispValue::String(_))
        } else {
            false
        }
    })
}

// The counting pass retains no document bytes. Serde remains authoritative for
// UTF-8, escaping, indentation and the already-projected object's keys.
#[derive(Default)]
struct OutputByteCounter<'a> {
    bytes: usize,
    exceeded: bool,
    cancellation: Option<&'a AtomicBool>,
    cancelled: bool,
}

impl std::io::Write for OutputByteCounter<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if check_cancellation(self.cancellation, "output-write", 0).is_err() {
            self.cancelled = true;
            // Interrupted is retried by write_all, so it cannot mean cancelled.
            return Err(std::io::Error::other("Lisp evaluation cancelled"));
        }
        if bytes.len() > MAX_OUTPUT_BYTES - self.bytes {
            self.exceeded = true;
            return Err(std::io::Error::other("max_output_bytes exceeded"));
        }
        self.bytes += bytes.len();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn check_output_json_depth(
    value: &Value,
    depth: u64,
    cancellation: Option<&AtomicBool>,
) -> Result<(), LispError> {
    check_cancellation(cancellation, "output-depth", 1)?;
    if depth >= MAX_JSON_DEPTH {
        return Err(LispError::OutputDepthLimitExceeded(MAX_JSON_DEPTH));
    }
    match value {
        Value::String(text) if text.len() > MAX_OUTPUT_BYTES => {
            return Err(LispError::Runtime(format!(
                "max_output_bytes exceeded; allowed {MAX_OUTPUT_BYTES} pretty JSON UTF-8 bytes"
            )));
        }
        Value::Array(values) => {
            for value in values {
                check_output_json_depth(value, depth + 1, cancellation)?;
            }
        }
        Value::Object(values) => {
            for (key, value) in values {
                check_cancellation(cancellation, "output-key", 1)?;
                if key.len() > MAX_OUTPUT_BYTES {
                    return Err(LispError::Runtime(format!(
                        "max_output_bytes exceeded; allowed {MAX_OUTPUT_BYTES} pretty JSON UTF-8 bytes"
                    )));
                }
                check_output_json_depth(value, depth + 1, cancellation)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn pretty_json_output_size(value: &Value) -> Result<usize, LispError> {
    pretty_json_output_size_with_cancellation(value, None)
}

fn pretty_json_output_size_with_cancellation(
    value: &Value,
    cancellation: Option<&AtomicBool>,
) -> Result<usize, LispError> {
    // Public formatting also accepts Rust-created Values, not just sandbox
    // results. Bound recursion before entering serde's recursive serializer.
    check_output_json_depth(value, 0, cancellation)?;
    check_cancellation(cancellation, "output-count-before", 0)?;
    let mut counter = OutputByteCounter {
        cancellation,
        ..OutputByteCounter::default()
    };
    serde_json::to_writer_pretty(&mut counter, value).map_err(|error| {
        if counter.cancelled {
            LispError::Cancelled
        } else if counter.exceeded {
            LispError::Runtime(format!(
                "max_output_bytes exceeded; allowed {MAX_OUTPUT_BYTES} pretty JSON UTF-8 bytes"
            ))
        } else {
            LispError::Runtime(format!("failed to count pretty JSON output: {error}"))
        }
    })?;
    check_cancellation(cancellation, "output-count-after", 0)?;
    Ok(counter.bytes)
}

/// Format a result as pretty JSON, admitting at most [`MAX_OUTPUT_BYTES`] UTF-8
/// bytes before requesting the final document buffer. Also enforces the JSON
/// nesting boundary for raw Rust-created Values; no trusted-Value exemption.
/// This is a document bound, not a tool-envelope, total-heap or time quota.
pub fn format_json_output(value: &Value) -> Result<String, LispError> {
    let size = pretty_json_output_size(value)?;
    #[cfg(test)]
    tests::observe_output_allocation(size);
    let mut bytes = Vec::with_capacity(size);
    serde_json::to_writer_pretty(&mut bytes, value).map_err(|error| {
        LispError::Runtime(format!("failed to format pretty JSON output: {error}"))
    })?;
    String::from_utf8(bytes)
        .map_err(|error| LispError::Runtime(format!("pretty JSON output is not UTF-8: {error}")))
}

// ── Public API ──────────────────────────────────────────────────────────────

/// Evaluate a Lisp form against a JSON environment, returning a JSON result.
///
/// Shared by the agent tool and corpus Lisp query parser. `form` is Lisp
/// source; `env_json` keys become top-level bindings, with values converted
/// via `from_json` (objects become association lists).
pub fn eval_sandboxed(form: &str, env_json: &Value) -> Result<Value, LispError> {
    eval_sandboxed_with_budget(form, env_json, DEFAULT_MAX_STEPS, DEFAULT_MAX_DEPTH)
}

/// Evaluate with a per-invocation, monotonic cancellation flag.
///
/// The caller requests cancellation by storing `true` with Release ordering;
/// checkpoints load with Acquire and return [`LispError::Cancelled`]. The flag
/// is never reset. Existing work/depth/output limits remain independent.
/// Custom scans and traversals check each iteration. Bounded std operations
/// (including scalar string operations), raw JSON conversion and destruction
/// are nonpreemptible; scope teardown always completes before this returns.
/// This is cooperative cancellation, not a time or heap quota.
pub fn eval_sandboxed_with_cancellation(
    form: &str,
    env_json: &Value,
    max_steps: u64,
    max_depth: u64,
    cancellation: Arc<AtomicBool>,
) -> Result<Value, LispError> {
    eval_sandboxed_inner(
        form,
        env_json,
        max_steps,
        max_depth,
        Some(cancellation),
        DEFAULT_EVAL_CEILING,
    )
}

pub fn eval_sandboxed_with_budget(
    form: &str,
    env_json: &Value,
    max_steps: u64,
    max_depth: u64,
) -> Result<Value, LispError> {
    eval_sandboxed_inner(
        form,
        env_json,
        max_steps,
        max_depth,
        None,
        DEFAULT_EVAL_CEILING,
    )
}

/// Evaluate a repository skill gate under its larger admission ceiling.
/// The public `eval_sandboxed_with_budget` contract is unchanged.
pub fn eval_skill_gate_with_budget(
    form: &str,
    env_json: &Value,
    max_steps: u64,
    max_depth: u64,
) -> Result<Value, LispError> {
    eval_sandboxed_inner(
        form,
        env_json,
        max_steps,
        max_depth,
        None,
        SKILL_GATE_EVAL_CEILING,
    )
}

fn eval_sandboxed_inner(
    form: &str,
    env_json: &Value,
    max_steps: u64,
    max_depth: u64,
    cancellation: Option<Arc<AtomicBool>>,
    ceiling: EvalCeiling,
) -> Result<Value, LispError> {
    check_cancellation(cancellation.as_deref(), "entry", 0)?;
    for (field, requested, allowed) in [
        ("max_steps", max_steps, ceiling.steps),
        ("max_depth", max_depth, ceiling.depth),
    ] {
        if requested > allowed {
            return Err(LispError::Runtime(format!(
                "{field} requested {requested}; allowed {allowed}"
            )));
        }
    }
    let mut budget = EvalBudget::new(max_steps, max_depth);
    budget.cancellation = cancellation;
    // This guard belongs only to the stateless JSON boundary. Raw eval callers
    // retain ownership of their environments and may reuse escaping closures.
    budget.invocation_scopes = Some(Rc::new(InvocationScopes::default()));
    let parsed = parse_with_budget(form, &mut budget, ceiling.source_bytes)?;
    charge_json(env_json, &mut budget, 0)?;
    if parsed.is_empty() {
        pretty_json_output_size_with_cancellation(&Value::Null, budget.cancellation.as_deref())?;
        budget.check_cancelled()?;
        return Ok(Value::Null);
    }
    let env = budget.new_scope(Env::new_root())?;
    if let Value::Object(obj) = env_json {
        for (k, v) in obj {
            // charge_json bounds this raw conversion by max_steps/max_depth.
            // Copying/JSON conversion is nonpreemptible, bracketed per binding.
            check_cancellation(budget.cancellation.as_deref(), "json-input-before", 0)?;
            env.borrow_mut().define(k.clone(), from_json(v));
            check_cancellation(budget.cancellation.as_deref(), "json-input-after", 0)?;
        }
    }
    let mut result = LispValue::Nil;
    for form in &parsed {
        result = eval_with_budget(env.clone(), form, &mut budget)?;
    }
    charge_value(&result, &mut budget, 0)?;
    charge_output_layout(&result, &mut budget, 0)?;
    // charge_value/layout bound expanded copying by max_steps and JSON depth.
    check_cancellation(budget.cancellation.as_deref(), "json-output-before", 0)?;
    let result = to_json(&result);
    check_cancellation(budget.cancellation.as_deref(), "json-output-after", 0)?;
    pretty_json_output_size_with_cancellation(&result, budget.cancellation.as_deref())?;
    // Teardown is infallible and deliberately uninterruptible. Recheck after
    // it as well, before returning the Value to the caller's publication fence.
    drop(budget.invocation_scopes.take());
    check_cancellation(budget.cancellation.as_deref(), "publish", 0)?;
    Ok(result)
}

// ── Tests ───────────────────────────────────────────────────────────────────
// These tests guard the `lisp_eval` tool's sandbox boundaries:
// an LLM-supplied form cannot loop forever (step budget), blow the
// stack (depth budget), or escape the environment (no ambient access).

#[cfg(test)]
mod property_tests;

#[cfg(test)]
mod tests;

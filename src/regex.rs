//! Compact Thompson NFA regular expression engine for world-name filters.
//!
//! Guarantees O(S * N) worst-case matching time (S = NFA states, N = input characters)
//! with zero backtracking, while avoiding the ~52 KiB code/data footprint of `regex-lite`.

const MAX_STATES: usize = 4096;
const MAX_REPEAT: usize = 1024;
const MAX_DEPTH: usize = 64;

/// Error returned when a regular expression pattern is malformed or exceeds NFA limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegexError;

#[derive(Debug, Clone, Copy, Default)]
struct Flags {
    case_insensitive: bool,
    dot_all: bool,
    multiline: bool,
}

#[derive(Debug, Clone)]
enum CharPred {
    Char(char, bool),
    Any(bool), // dot_all
    Class {
        negated: bool,
        ci: bool,
        ranges: Vec<(char, char)>,
        shorthands: u8, // bitmask: 1=\d, 2=\D, 4=\w, 8=\W, 16=\s, 32=\S
    },
}

const SH_DIGIT: u8 = 1;
const SH_NOT_DIGIT: u8 = 2;
const SH_WORD: u8 = 4;
const SH_NOT_WORD: u8 = 8;
const SH_SPACE: u8 = 16;
const SH_NOT_SPACE: u8 = 32;

impl CharPred {
    fn matches(&self, ch: char) -> bool {
        match self {
            Self::Char(c, ci) => {
                if *ci {
                    ch.eq_ignore_ascii_case(c)
                } else {
                    ch == *c
                }
            }
            Self::Any(dot_all) => *dot_all || ch != '\n',
            Self::Class {
                negated,
                ci,
                ranges,
                shorthands,
            } => {
                let mut hit = false;
                if *shorthands != 0 {
                    let is_d = ch.is_ascii_digit();
                    let is_w = ch.is_ascii_alphanumeric() || ch == '_';
                    let is_s = matches!(ch, ' ' | '\t' | '\n' | '\r' | '\x0C' | '\x0B');
                    hit |= ((*shorthands & SH_DIGIT) != 0 && is_d)
                        || ((*shorthands & SH_NOT_DIGIT) != 0 && !is_d)
                        || ((*shorthands & SH_WORD) != 0 && is_w)
                        || ((*shorthands & SH_NOT_WORD) != 0 && !is_w)
                        || ((*shorthands & SH_SPACE) != 0 && is_s)
                        || ((*shorthands & SH_NOT_SPACE) != 0 && !is_s);
                }
                if !hit {
                    let c_lo = if *ci { ch.to_ascii_lowercase() } else { ch };
                    let c_hi = if *ci { ch.to_ascii_uppercase() } else { ch };
                    for &(lo, hi) in ranges {
                        if (ch >= lo && ch <= hi)
                            || (*ci && ((c_lo >= lo && c_lo <= hi) || (c_hi >= lo && c_hi <= hi)))
                        {
                            hit = true;
                            break;
                        }
                    }
                }
                hit ^ *negated
            }
        }
    }
}

#[derive(Debug, Clone)]
enum Inst {
    Pred(CharPred, usize),
    Split(usize, usize),
    Jmp(usize),
    Start { multiline: bool, next: usize },
    End { multiline: bool, next: usize },
    Match,
}

/// Compiled Thompson NFA regular expression.
#[derive(Debug, Clone)]
pub struct Regex {
    insts: Vec<Inst>,
    start: usize,
}

/// Recursive-descent regex AST used during compilation so bounded `{m,n}` can clone subtrees cleanly.
#[derive(Clone)]
enum Expr {
    Empty,
    Pred(CharPred),
    Start(bool),
    End(bool),
    Concat(Vec<Expr>),
    Alt(Vec<Expr>),
    Repeat {
        inner: Box<Expr>,
        min: usize,
        max: Option<usize>,
    },
}

struct Parser<'a> {
    chars: Vec<char>,
    pos: usize,
    flags: Flags,
    depth: usize,
    _marker: core::marker::PhantomData<&'a ()>,
}

impl<'a> Parser<'a> {
    fn new(pattern: &'a str) -> Self {
        Self {
            chars: pattern.chars().collect(),
            pos: 0,
            flags: Flags::default(),
            depth: 0,
            _marker: core::marker::PhantomData,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += 1;
        Some(ch)
    }

    fn parse_alt(&mut self) -> Result<Expr, ()> {
        let mut branches = Vec::new();
        branches.push(self.parse_concat()?);
        while self.peek() == Some('|') {
            self.pos += 1;
            branches.push(self.parse_concat()?);
        }
        if branches.len() == 1 {
            Ok(branches.pop().unwrap())
        } else {
            Ok(Expr::Alt(branches))
        }
    }

    fn parse_concat(&mut self) -> Result<Expr, ()> {
        let mut items = Vec::new();
        while let Some(ch) = self.peek() {
            if ch == '|' || ch == ')' {
                break;
            }
            if let Some(atom) = self.parse_quantified()? {
                items.push(atom);
            }
        }
        match items.len() {
            0 => Ok(Expr::Empty),
            1 => Ok(items.pop().unwrap()),
            _ => Ok(Expr::Concat(items)),
        }
    }

    fn parse_quantified(&mut self) -> Result<Option<Expr>, ()> {
        let Some(expr) = self.parse_atom()? else {
            // Standalone inline flag directive like `(?i)` produces no atom and cannot be quantified.
            if matches!(self.peek(), Some('*' | '+' | '?'))
                || (self.peek() == Some('{') && self.try_parse_braces()?.is_some())
            {
                return Err(());
            }
            return Ok(None);
        };
        let Some((min, max)) = self.try_parse_quantifier()? else {
            return Ok(Some(expr));
        };
        // Non-greedy modifier (`*?`, `+?`, `??`, `{m,n}?`) does not affect `is_match`.
        if self.peek() == Some('?') {
            self.pos += 1;
        }
        // Reject chained quantifiers (`a**`, `a++`, `a{1}{2}`) — invalid in standard regex syntax
        // and prevents unbounded `Expr::Repeat` nesting.
        if matches!(self.peek(), Some('*' | '+' | '?'))
            || (self.peek() == Some('{') && self.try_parse_braces()?.is_some())
        {
            return Err(());
        }
        Ok(Some(Expr::Repeat {
            inner: Box::new(expr),
            min,
            max,
        }))
    }

    fn try_parse_quantifier(&mut self) -> Result<Option<(usize, Option<usize>)>, ()> {
        match self.peek() {
            Some('*') => {
                self.pos += 1;
                Ok(Some((0, None)))
            }
            Some('+') => {
                self.pos += 1;
                Ok(Some((1, None)))
            }
            Some('?') => {
                self.pos += 1;
                Ok(Some((0, Some(1))))
            }
            Some('{') => self.try_parse_braces(),
            _ => Ok(None),
        }
    }

    fn try_parse_braces(&mut self) -> Result<Option<(usize, Option<usize>)>, ()> {
        let saved = self.pos;
        self.pos += 1; // '{'
        let Some(min) = self.read_usize()? else {
            self.pos = saved;
            return Ok(None);
        };
        let max = match self.peek() {
            Some('}') => {
                self.pos += 1;
                Some(min)
            }
            Some(',') => {
                self.pos += 1;
                if self.peek() == Some('}') {
                    self.pos += 1;
                    None
                } else {
                    let Some(hi) = self.read_usize()? else {
                        return Err(());
                    };
                    if self.next() != Some('}') || hi < min {
                        return Err(());
                    }
                    Some(hi)
                }
            }
            _ => {
                self.pos = saved;
                return Ok(None);
            }
        };
        if min > MAX_REPEAT || max.is_some_and(|m| m > MAX_REPEAT) {
            return Err(());
        }
        Ok(Some((min, max)))
    }

    fn read_usize(&mut self) -> Result<Option<usize>, ()> {
        let start = self.pos;
        let mut val = 0usize;
        while let Some(ch) = self.peek() {
            let Some(d) = ch.to_digit(10) else {
                break;
            };
            val = val
                .checked_mul(10)
                .and_then(|v| v.checked_add(d as usize))
                .ok_or(())?;
            self.pos += 1;
        }
        Ok((self.pos > start).then_some(val))
    }

    fn parse_atom(&mut self) -> Result<Option<Expr>, ()> {
        let ch = self.next().ok_or(())?;
        match ch {
            '*' | '+' | '?' => Err(()),
            '.' => Ok(Some(Expr::Pred(CharPred::Any(self.flags.dot_all)))),
            '^' => Ok(Some(Expr::Start(self.flags.multiline))),
            '$' => Ok(Some(Expr::End(self.flags.multiline))),
            '[' => Ok(Some(Expr::Pred(self.parse_class()?))),
            '(' => self.parse_group(),
            '\\' => self.parse_escape(),
            c => Ok(Some(Expr::Pred(CharPred::Char(
                c,
                self.flags.case_insensitive,
            )))),
        }
    }

    fn parse_group(&mut self) -> Result<Option<Expr>, ()> {
        if self.depth >= MAX_DEPTH {
            return Err(());
        }
        self.depth += 1;
        let saved_flags = self.flags;
        let res = if self.peek() == Some('?') {
            self.pos += 1;
            let mut flags = self.flags;
            let mut clear = false;
            let mut saw_flag = false;
            let mut saw_clear_flag = false;
            loop {
                match self.peek() {
                    Some(':') if !clear || saw_clear_flag => {
                        self.pos += 1;
                        self.flags = flags;
                        let inner = self.parse_alt()?;
                        if self.next() != Some(')') {
                            return Err(());
                        }
                        self.flags = saved_flags;
                        break Ok(Some(inner));
                    }
                    Some(')') if saw_flag && (!clear || saw_clear_flag) => {
                        self.pos += 1;
                        self.flags = flags;
                        break Ok(None);
                    }
                    Some('-') if !clear => {
                        self.pos += 1;
                        clear = true;
                    }
                    Some('i') => {
                        self.pos += 1;
                        flags.case_insensitive = !clear;
                        saw_flag = true;
                        saw_clear_flag |= clear;
                    }
                    Some('s') => {
                        self.pos += 1;
                        flags.dot_all = !clear;
                        saw_flag = true;
                        saw_clear_flag |= clear;
                    }
                    Some('m') => {
                        self.pos += 1;
                        flags.multiline = !clear;
                        saw_flag = true;
                        saw_clear_flag |= clear;
                    }
                    _ => break Err(()),
                }
            }
        } else {
            let inner = self.parse_alt()?;
            if self.next() != Some(')') {
                Err(())
            } else {
                self.flags = saved_flags;
                Ok(Some(inner))
            }
        };
        self.depth -= 1;
        res
    }

    fn parse_escape(&mut self) -> Result<Option<Expr>, ()> {
        let ch = self.next().ok_or(())?;
        let expr = match ch {
            'A' => Expr::Start(false),
            'z' => Expr::End(false),
            'd' => Expr::Pred(shorthand_class(SH_DIGIT)),
            'D' => Expr::Pred(shorthand_class(SH_NOT_DIGIT)),
            'w' => Expr::Pred(shorthand_class(SH_WORD)),
            'W' => Expr::Pred(shorthand_class(SH_NOT_WORD)),
            's' => Expr::Pred(shorthand_class(SH_SPACE)),
            'S' => Expr::Pred(shorthand_class(SH_NOT_SPACE)),
            _ => {
                let c = self.decode_escaped_char(ch)?;
                Expr::Pred(CharPred::Char(c, self.flags.case_insensitive))
            }
        };
        Ok(Some(expr))
    }

    fn decode_escaped_char(&mut self, ch: char) -> Result<char, ()> {
        match ch {
            'n' => Ok('\n'),
            'r' => Ok('\r'),
            't' => Ok('\t'),
            'f' => Ok('\x0C'),
            'v' => Ok('\x0B'),
            'x' => {
                let h1 = self.next().and_then(|c| c.to_digit(16)).ok_or(())?;
                let h2 = self.next().and_then(|c| c.to_digit(16)).ok_or(())?;
                char::from_u32((h1 << 4) | h2).ok_or(())
            }
            c if !c.is_ascii_alphanumeric() => Ok(c),
            _ => Err(()),
        }
    }

    fn parse_class(&mut self) -> Result<CharPred, ()> {
        let negated = if self.peek() == Some('^') {
            self.pos += 1;
            true
        } else {
            false
        };
        let mut ranges = Vec::new();
        let mut shorthands = 0u8;
        let mut first = true;
        loop {
            let ch = self.next().ok_or(())?;
            if ch == ']' && !first {
                break;
            }
            first = false;
            if ch == '\\' {
                let esc = self.next().ok_or(())?;
                if let Some(bit) = shorthand_bit(esc) {
                    shorthands |= bit;
                    continue;
                }
                let start = self.decode_escaped_char(esc)?;
                self.push_class_item(start, &mut ranges)?;
            } else {
                self.push_class_item(ch, &mut ranges)?;
            }
        }
        Ok(CharPred::Class {
            negated,
            ci: self.flags.case_insensitive,
            ranges,
            shorthands,
        })
    }

    fn push_class_item(&mut self, start: char, ranges: &mut Vec<(char, char)>) -> Result<(), ()> {
        if self.peek() == Some('-') && self.chars.get(self.pos + 1).copied() != Some(']') {
            self.pos += 1; // '-'
            let end_ch = self.next().ok_or(())?;
            let end = if end_ch == '\\' {
                let esc = self.next().ok_or(())?;
                if shorthand_bit(esc).is_some() {
                    return Err(());
                }
                self.decode_escaped_char(esc)?
            } else {
                end_ch
            };
            if end < start {
                return Err(());
            }
            ranges.push((start, end));
        } else {
            ranges.push((start, start));
        }
        Ok(())
    }
}

const fn shorthand_bit(ch: char) -> Option<u8> {
    match ch {
        'd' => Some(SH_DIGIT),
        'D' => Some(SH_NOT_DIGIT),
        'w' => Some(SH_WORD),
        'W' => Some(SH_NOT_WORD),
        's' => Some(SH_SPACE),
        'S' => Some(SH_NOT_SPACE),
        _ => None,
    }
}

fn shorthand_class(bit: u8) -> CharPred {
    CharPred::Class {
        negated: false,
        ci: false,
        ranges: Vec::new(),
        shorthands: bit,
    }
}

struct Compiler {
    insts: Vec<Inst>,
}

impl Compiler {
    fn emit(&mut self, inst: Inst) -> Result<usize, ()> {
        if self.insts.len() >= MAX_STATES {
            return Err(());
        }
        let idx = self.insts.len();
        self.insts.push(inst);
        Ok(idx)
    }

    /// Compiles `expr` to flow into `cont`, returning the entry state index.
    fn compile(&mut self, expr: &Expr, cont: usize) -> Result<usize, ()> {
        match expr {
            Expr::Empty => Ok(cont),
            Expr::Pred(p) => self.emit(Inst::Pred(p.clone(), cont)),
            Expr::Start(multiline) => self.emit(Inst::Start {
                multiline: *multiline,
                next: cont,
            }),
            Expr::End(multiline) => self.emit(Inst::End {
                multiline: *multiline,
                next: cont,
            }),
            Expr::Concat(items) => {
                let mut next = cont;
                for item in items.iter().rev() {
                    next = self.compile(item, next)?;
                }
                Ok(next)
            }
            Expr::Alt(branches) => {
                let mut acc = self.compile(branches.last().unwrap(), cont)?;
                for branch in branches[..branches.len() - 1].iter().rev() {
                    let left = self.compile(branch, cont)?;
                    acc = self.emit(Inst::Split(left, acc))?;
                }
                Ok(acc)
            }
            Expr::Repeat { inner, min, max } => {
                let mut next = cont;
                match max {
                    None => {
                        // Zero-or-more tail: split(body, next), where body loops back to split.
                        let split = self.emit(Inst::Jmp(0))?;
                        let body = self.compile(inner, split)?;
                        self.insts[split] = Inst::Split(body, next);
                        next = split;
                    }
                    Some(hi) => {
                        // Optional copies: (hi - min) times `split(inner, next)`.
                        for _ in 0..(hi - min) {
                            let body = self.compile(inner, next)?;
                            next = self.emit(Inst::Split(body, next))?;
                        }
                    }
                }
                for _ in 0..*min {
                    next = self.compile(inner, next)?;
                }
                Ok(next)
            }
        }
    }
}

impl Regex {
    /// Compiles a regular expression pattern into a Thompson NFA.
    ///
    /// Time complexity: O(S) in the compiled NFA state count `S` (bounded by `MAX_STATES`).
    pub fn new(pattern: &str) -> Result<Self, RegexError> {
        let mut parser = Parser::new(pattern);
        let ast = parser.parse_alt().map_err(|()| RegexError)?;
        if parser.pos != parser.chars.len() {
            return Err(RegexError);
        }
        let mut compiler = Compiler { insts: Vec::new() };
        let m = compiler.emit(Inst::Match).map_err(|()| RegexError)?;
        let start = compiler.compile(&ast, m).map_err(|()| RegexError)?;
        Ok(Self {
            insts: compiler.insts,
            start,
        })
    }

    /// Returns whether `text` contains a match for this regular expression.
    ///
    /// Time complexity: O(S * N) worst-case in NFA state count `S` and character count `N`.
    pub fn is_match(&self, text: &str) -> bool {
        let n_states = self.insts.len();
        let mut cur = Vec::with_capacity(16);
        let mut nxt = Vec::with_capacity(16);
        let mut stack = Vec::with_capacity(16);
        let mut seen = vec![0u32; n_states];
        let mut gen_id = 0u32;

        let add_closure = |seed: usize,
                               at_start_all: bool,
                               at_start_line: bool,
                               at_end_all: bool,
                               at_end_line: bool,
                               out: &mut Vec<usize>,
                               seen: &mut [u32],
                               gen_val: u32,
                               stack: &mut Vec<usize>|
         -> bool {
            stack.clear();
            stack.push(seed);
            while let Some(s) = stack.pop() {
                if seen[s] == gen_val {
                    continue;
                }
                seen[s] = gen_val;
                match &self.insts[s] {
                    Inst::Match => return true,
                    Inst::Jmp(t) => stack.push(*t),
                    Inst::Split(a, b) => {
                        stack.push(*b);
                        stack.push(*a);
                    }
                    Inst::Start { multiline, next } => {
                        if at_start_all || (*multiline && at_start_line) {
                            stack.push(*next);
                        }
                    }
                    Inst::End { multiline, next } => {
                        if at_end_all || (*multiline && at_end_line) {
                            stack.push(*next);
                        }
                    }
                    Inst::Pred(_, _) => out.push(s),
                }
            }
            false
        };

        let mut chars = text.chars().peekable();
        let mut prev: Option<char> = None;
        let mut is_first = true;

        loop {
            let next_ch = chars.peek().copied();
            let at_start_all = is_first;
            let at_start_line = is_first || prev == Some('\n');
            let at_end_all = next_ch.is_none();
            let at_end_line = next_ch.is_none() || next_ch == Some('\n');

            // Inject a fresh unanchored start thread at every character boundary,
            // and re-close any active states across boundary anchors (`$`, `^`).
            gen_id = gen_id.wrapping_add(1);
            if gen_id == 0 {
                seen.fill(0);
                gen_id = 1;
            }
            nxt.clear();
            for &s in &cur {
                if add_closure(
                    s,
                    at_start_all,
                    at_start_line,
                    at_end_all,
                    at_end_line,
                    &mut nxt,
                    &mut seen,
                    gen_id,
                    &mut stack,
                ) {
                    return true;
                }
            }
            if add_closure(
                self.start,
                at_start_all,
                at_start_line,
                at_end_all,
                at_end_line,
                &mut nxt,
                &mut seen,
                gen_id,
                &mut stack,
            ) {
                return true;
            }

            let Some(ch) = chars.next() else {
                return false;
            };
            cur.clear();
            for &s in &nxt {
                if let Inst::Pred(pred, target) = &self.insts[s]
                    && pred.matches(ch)
                {
                    cur.push(*target);
                }
            }
            prev = Some(ch);
            is_first = false;
        }
    }
}


// ---- Regular expressions, for `import re` ----

#[derive(Clone, Debug)]
enum RatReNode {
    Empty,
    Char(char),
    Any,
    /// Ranges, classes like `\d`, and whether it is `[^...]`.
    Set(Vec<RatReItem>, bool),
    Start,
    End,
    TextStart,
    TextEnd,
    Word(bool),
    Group(Box<RatReNode>, usize),
    Again(usize),
    Look { node: Box<RatReNode>, ahead: bool, wanted: bool },
    Many { node: Box<RatReNode>, least: usize, most: usize, greedy: bool },
    All(Vec<RatReNode>),
    Either(Vec<RatReNode>),
}

#[derive(Clone, Debug)]
enum RatReItem {
    Range(char, char),
    Class(char),
}

const RAT_RE_I: i64 = 2;
const RAT_RE_M: i64 = 8;
const RAT_RE_S: i64 = 16;
const RAT_RE_X: i64 = 64;

struct RatReParser {
    text: Vec<char>,
    pos: usize,
    flags: i64,
    groups: usize,
    names: Vec<(String, usize)>,
}

fn rat_re_fail(why: &str, at: usize) -> ! {
    rat_raise("re__error", format!("{} at position {}", why, at))
}

impl RatReParser {
    fn peek(&self) -> Option<char> {
        self.text.get(self.pos).copied()
    }

    fn eat(&mut self, c: char) -> bool {
        let found = self.peek() == Some(c);
        self.pos += found as usize;
        found
    }

    fn next(&mut self) -> char {
        let Some(c) = self.peek() else { rat_re_fail("unexpected end of pattern", self.pos) };
        self.pos += 1;
        c
    }

    fn until(&mut self, end: char) -> String {
        let start = self.pos;
        while self.next() != end {}
        self.text[start..self.pos - 1].iter().collect()
    }

    fn either(&mut self) -> RatReNode {
        let mut options = vec![self.all()];
        while self.eat('|') {
            options.push(self.all());
        }
        if options.len() == 1 { options.remove(0) } else { RatReNode::Either(options) }
    }

    fn all(&mut self) -> RatReNode {
        let mut nodes = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            if self.flags & RAT_RE_X != 0 && (c.is_whitespace() || c == '#') {
                self.pos += 1;
                while c == '#' && self.peek().is_some_and(|c| c != '\n') {
                    self.pos += 1;
                }
                continue;
            }
            let at = self.pos;
            let node = self.one();
            nodes.push(self.repeated(node, at));
        }
        if nodes.len() == 1 { nodes.remove(0) } else { RatReNode::All(nodes) }
    }

    fn number(&mut self) -> Option<usize> {
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.pos += 1;
        }
        self.text[start..self.pos].iter().collect::<String>().parse().ok()
    }

    fn repeated(&mut self, node: RatReNode, at: usize) -> RatReNode {
        let start = self.pos;
        let (least, most) = match self.peek() {
            Some('*') => (0, usize::MAX),
            Some('+') => (1, usize::MAX),
            Some('?') => (0, 1),
            Some('{') => {
                self.pos += 1;
                let least = self.number();
                let most = if self.eat(',') { self.number().or(Some(usize::MAX)) } else { least };
                if !self.eat('}') || most.is_none() {
                    // `{` is an ordinary character here.
                    self.pos = start;
                    return node;
                }
                self.pos -= 1;
                (least.unwrap_or(0), most.unwrap_or(0))
            }
            _ => return node,
        };
        if least > most {
            rat_re_fail("min repeat greater than max repeat", start);
        }
        if matches!(node, RatReNode::Start | RatReNode::Empty) {
            rat_re_fail("nothing to repeat", at);
        }
        self.pos += 1;
        let greedy = !self.eat('?');
        if matches!(self.peek(), Some('*' | '+' | '?')) {
            rat_re_fail("multiple repeat", self.pos);
        }
        RatReNode::Many { node: Box::new(node), least, most, greedy }
    }

    fn one(&mut self) -> RatReNode {
        let at = self.pos;
        match self.next() {
            '.' => RatReNode::Any,
            '^' => RatReNode::Start,
            '$' => RatReNode::End,
            '*' | '+' | '?' => rat_re_fail("nothing to repeat", at),
            '[' => self.set(),
            '\\' => self.escape(),
            '(' => self.group(at),
            c => RatReNode::Char(c),
        }
    }

    fn group(&mut self, at: usize) -> RatReNode {
        let mut number = None;
        let mut look = None;
        if self.eat('?') {
            match self.next() {
                ':' => {}
                '#' => {
                    self.until(')');
                    return RatReNode::Empty;
                }
                '=' => look = Some((true, true)),
                '!' => look = Some((true, false)),
                '<' if self.eat('=') => look = Some((false, true)),
                '<' if self.eat('!') => look = Some((false, false)),
                'P' if self.eat('=') => {
                    let name = self.until(')');
                    return RatReNode::Again(self.named(&name, at));
                }
                'P' if self.eat('<') => {
                    let name = self.until('>');
                    if self.names.iter().any(|(n, _)| *n == name) {
                        rat_re_fail("redefinition of group name", at);
                    }
                    self.groups += 1;
                    self.names.push((name, self.groups));
                    number = Some(self.groups);
                }
                _ => {
                    self.pos -= 1;
                    let flags = self.until(')');
                    for c in flags.chars() {
                        self.flags |= match c {
                            'i' => RAT_RE_I,
                            'm' => RAT_RE_M,
                            's' => RAT_RE_S,
                            'x' => RAT_RE_X,
                            'a' | 'u' => 0,
                            _ => rat_re_fail("unknown extension", at + 1),
                        };
                    }
                    return RatReNode::Empty;
                }
            }
        } else {
            self.groups += 1;
            number = Some(self.groups);
        }
        let node = Box::new(self.either());
        if !self.eat(')') {
            rat_re_fail("missing ), unterminated subpattern", at);
        }
        match (look, number) {
            (Some((ahead, wanted)), _) => {
                if !ahead && node.width().is_none() {
                    rat_raise("re__error", "look-behind requires fixed-width pattern".to_string());
                }
                RatReNode::Look { node, ahead, wanted }
            }
            (None, Some(n)) => RatReNode::Group(node, n),
            (None, None) => RatReNode::All(vec![*node]),
        }
    }

    fn named(&self, name: &str, at: usize) -> usize {
        let found = self.names.iter().find(|(n, _)| n == name);
        found.map(|(_, i)| *i).unwrap_or_else(|| rat_re_fail(&format!("unknown group name '{}'", name), at))
    }

    fn escaped_char(&mut self, c: char) -> char {
        let digits = match c {
            'n' => return '\n',
            't' => return '\t',
            'r' => return '\r',
            'f' => return '\x0c',
            'v' => return '\x0b',
            'a' => return '\x07',
            '0' => return '\0',
            'x' => 2,
            'u' => 4,
            c if c.is_ascii_alphanumeric() => rat_re_fail(&format!("bad escape \\{}", c), self.pos - 2),
            c => return c,
        };
        let hex: String = (0..digits).map(|_| self.next()).collect();
        let code = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32);
        code.unwrap_or_else(|| rat_re_fail("incomplete escape", self.pos))
    }

    fn escape(&mut self) -> RatReNode {
        let c = self.next();
        match c {
            'd' | 'D' | 'w' | 'W' | 's' | 'S' => RatReNode::Set(vec![RatReItem::Class(c)], false),
            'b' => RatReNode::Word(true),
            'B' => RatReNode::Word(false),
            'A' => RatReNode::TextStart,
            'Z' => RatReNode::TextEnd,
            '1'..='9' => {
                self.pos -= 1;
                let at = self.pos;
                let n = self.number().unwrap_or(0);
                if n > self.groups {
                    rat_re_fail(&format!("invalid group reference {}", n), at);
                }
                RatReNode::Again(n)
            }
            c => RatReNode::Char(self.escaped_char(c)),
        }
    }

    fn set(&mut self) -> RatReNode {
        let at = self.pos - 1;
        let negated = self.eat('^');
        let mut items = Vec::new();
        loop {
            if self.pos >= self.text.len() {
                rat_re_fail("unterminated character set", at);
            }
            let c = self.next();
            if c == ']' && !items.is_empty() {
                return RatReNode::Set(items, negated);
            }
            let first = match self.set_item(c) {
                Ok(c) => c,
                Err(class) => {
                    items.push(RatReItem::Class(class));
                    continue;
                }
            };
            let is_range = self.peek() == Some('-') && self.text.get(self.pos + 1).is_some_and(|c| *c != ']');
            if !is_range {
                items.push(RatReItem::Range(first, first));
                continue;
            }
            self.pos += 1;
            let c = self.next();
            match self.set_item(c) {
                Ok(last) if first <= last => items.push(RatReItem::Range(first, last)),
                _ => rat_re_fail("bad character range", at),
            }
        }
    }

    fn set_item(&mut self, c: char) -> Result<char, char> {
        if c != '\\' {
            return Ok(c);
        }
        match self.next() {
            c @ ('d' | 'D' | 'w' | 'W' | 's' | 'S') => Err(c),
            'b' => Ok('\x08'),
            c => Ok(self.escaped_char(c)),
        }
    }
}

impl RatReNode {
    /// How many characters it matches, if that is always the same.
    fn width(&self) -> Option<usize> {
        match self {
            RatReNode::Char(_) | RatReNode::Any | RatReNode::Set(..) => Some(1),
            RatReNode::Group(node, _) => node.width(),
            RatReNode::Many { node, least, most, .. } if least == most => Some(node.width()? * least),
            RatReNode::Many { .. } | RatReNode::Again(_) => None,
            RatReNode::All(nodes) => nodes.iter().map(|n| n.width()).sum(),
            RatReNode::Either(nodes) => {
                let first = nodes.first()?.width()?;
                nodes.iter().all(|n| n.width() == Some(first)).then_some(first)
            }
            _ => Some(0),
        }
    }
}

#[derive(Debug)]
enum RatReStep {
    Char(char),
    Any,
    Set(Vec<RatReItem>, bool),
    Start,
    End,
    TextStart,
    TextEnd,
    Word(bool),
    Save(usize),
    Again(usize),
    /// Goes on at the first step, and at the second one if that fails.
    Split(usize, usize),
    Jump(usize),
    /// Starts a loop: no round began yet.
    Unmark(usize),
    /// Begins another round of a loop, or goes on after it. A round that matched nothing is the last.
    Loop { mark: usize, out: usize, greedy: bool },
    /// Goes over as many of these single characters as it can, and gives them back one by one.
    Run { least: usize, most: usize },
    Look { end: usize, width: Option<usize>, wanted: bool },
    Found,
}

struct RatRe {
    steps: Vec<RatReStep>,
    groups: usize,
    marks: usize,
    names: Vec<(String, usize)>,
    flags: i64,
    /// For each step that takes one character: the ASCII characters it matches, one bit for each.
    ascii: Vec<u128>,
    /// The step that takes the first character of every match, if there is one.
    first: Option<usize>,
}

/// What to do if the steps after a choice fail.
enum RatReUndo {
    Go(usize, usize),
    Set(usize, Option<usize>),
    /// The step after a run, where it started at least, and where it can stop now.
    Less(usize, usize, usize),
    /// The first step of a round of a loop, where it starts, and its mark.
    Round(usize, usize, usize),
}

impl RatRe {
    /// Notes what makes matching quick.
    fn prepare(&mut self) {
        let matches = |step: &RatReStep| {
            (0..128u8).filter(|c| self.matches_slowly(step, *c as char)).fold(0u128, |all, c| all | 1 << c)
        };
        self.ascii = self.steps.iter().map(matches).collect();
        let mut at = 0;
        while matches!(self.steps[at], RatReStep::Save(_)) {
            at += 1;
        }
        self.first = match self.steps[at] {
            RatReStep::Char(_) | RatReStep::Any | RatReStep::Set(..) => Some(at),
            RatReStep::Run { least, .. } if least > 0 => Some(at + 1),
            _ => None,
        };
    }

    /// Does the step `at` match the character `c`?
    #[inline(always)]
    fn matches_one(&self, at: usize, c: char) -> bool {
        match c.is_ascii() {
            true => self.ascii[at] >> (c as u32) & 1 == 1,
            false => self.matches_slowly(&self.steps[at], c),
        }
    }

    fn add(&mut self, node: &RatReNode) {
        match node {
            RatReNode::Empty => {}
            RatReNode::Char(c) => self.steps.push(RatReStep::Char(self.fold(*c))),
            RatReNode::Any => self.steps.push(RatReStep::Any),
            RatReNode::Set(items, negated) => self.steps.push(RatReStep::Set(items.clone(), *negated)),
            RatReNode::Start => self.steps.push(RatReStep::Start),
            RatReNode::End => self.steps.push(RatReStep::End),
            RatReNode::TextStart => self.steps.push(RatReStep::TextStart),
            RatReNode::TextEnd => self.steps.push(RatReStep::TextEnd),
            RatReNode::Word(wanted) => self.steps.push(RatReStep::Word(*wanted)),
            RatReNode::Again(n) => self.steps.push(RatReStep::Again(*n)),
            RatReNode::Group(node, n) => {
                self.steps.push(RatReStep::Save(2 * n));
                self.add(node);
                self.steps.push(RatReStep::Save(2 * n + 1));
            }
            RatReNode::All(nodes) => nodes.iter().for_each(|n| self.add(n)),
            RatReNode::Either(nodes) => {
                let mut ends = Vec::new();
                for (i, n) in nodes.iter().enumerate() {
                    if i + 1 == nodes.len() {
                        self.add(n);
                        break;
                    }
                    let split = self.steps.len();
                    self.steps.push(RatReStep::Found);
                    self.add(n);
                    ends.push(self.steps.len());
                    self.steps.push(RatReStep::Found);
                    self.steps[split] = RatReStep::Split(split + 1, self.steps.len());
                }
                for end in ends {
                    self.steps[end] = RatReStep::Jump(self.steps.len());
                }
            }
            RatReNode::Look { node, ahead, wanted } => {
                let look = self.steps.len();
                self.steps.push(RatReStep::Found);
                self.add(node);
                self.steps.push(RatReStep::Found);
                let width = if *ahead { None } else { node.width() };
                self.steps[look] = RatReStep::Look { end: self.steps.len(), width, wanted: *wanted };
            }
            RatReNode::Many { node, least, most, greedy } => {
                let is_single = matches!(node.as_ref(), RatReNode::Char(_) | RatReNode::Any | RatReNode::Set(..));
                if is_single && *greedy {
                    self.steps.push(RatReStep::Run { least: *least, most: *most });
                    return self.add(node);
                }
                (0..*least).for_each(|_| self.add(node));
                let split = |greedy: bool, on: usize, out: usize| {
                    if greedy { RatReStep::Split(on, out) } else { RatReStep::Split(out, on) }
                };
                if *most == usize::MAX {
                    let mark = self.marks;
                    self.marks += 1;
                    self.steps.push(RatReStep::Unmark(mark));
                    let start = self.steps.len();
                    self.steps.push(RatReStep::Found);
                    self.add(node);
                    self.steps.push(RatReStep::Jump(start));
                    self.steps[start] = RatReStep::Loop { mark, out: self.steps.len(), greedy: *greedy };
                } else {
                    let mut splits = Vec::new();
                    for _ in *least..*most {
                        splits.push(self.steps.len());
                        self.steps.push(RatReStep::Found);
                        self.add(node);
                    }
                    for at in splits {
                        self.steps[at] = split(*greedy, at + 1, self.steps.len());
                    }
                }
            }
        }
    }

    fn fold(&self, c: char) -> char {
        if self.flags & RAT_RE_I == 0 {
            return c;
        }
        let mut lower = c.to_lowercase();
        match (lower.next(), lower.next()) {
            (Some(l), None) => l,
            _ => c,
        }
    }

    fn class(class: char, c: char) -> bool {
        match class {
            'd' => c.is_numeric() && c.to_digit(10).is_some() || c.is_numeric() && !c.is_ascii(),
            'w' => c.is_alphanumeric() || c == '_',
            's' => c.is_whitespace() || ('\x1c'..='\x1f').contains(&c),
            _ => !Self::class(class.to_ascii_lowercase(), c),
        }
    }

    fn in_set(&self, items: &[RatReItem], c: char) -> bool {
        let has = |c: char| {
            items.iter().any(|i| match i {
                RatReItem::Range(a, b) => *a <= c && c <= *b,
                RatReItem::Class(k) => Self::class(*k, c),
            })
        };
        has(c) || self.flags & RAT_RE_I != 0 && (c.to_lowercase().any(has) || c.to_uppercase().any(has))
    }

    fn matches_slowly(&self, step: &RatReStep, c: char) -> bool {
        match step {
            RatReStep::Char(x) => self.fold(c) == *x,
            RatReStep::Any => c != '\n' || self.flags & RAT_RE_S != 0,
            RatReStep::Set(items, negated) => self.in_set(items, c) != *negated,
            _ => false,
        }
    }

    /// Runs the steps from `start` on, at `pos` of `text`. `saved` are the ends of the groups, and
    /// then the marks. Gives the position after the match, which can't be `not_at`.
    fn run(&self, text: &[char], start: usize, pos: usize, saved: &mut Vec<Option<usize>>, whole: bool, not_at: Option<usize>, stack: &mut Vec<RatReUndo>) -> Option<usize> {
        stack.clear();
        let (mut at, mut pos) = (start, pos);
        let marks = 2 * (self.groups + 1);
        let is_word = |i: usize| text.get(i).is_some_and(|c| Self::class('w', *c));
        loop {
            let ok = match &self.steps[at] {
                RatReStep::Found if whole && pos != text.len() => false,
                RatReStep::Found if not_at == Some(pos) => false,
                RatReStep::Found => return Some(pos),
                RatReStep::Char(_) | RatReStep::Any | RatReStep::Set(..) => {
                    let ok = text.get(pos).is_some_and(|c| self.matches_one(at, *c));
                    pos += 1;
                    ok
                }
                RatReStep::Start => pos == 0 || self.flags & RAT_RE_M != 0 && text[pos - 1] == '\n',
                RatReStep::End => {
                    pos == text.len()
                        || text[pos] == '\n' && (pos + 1 == text.len() || self.flags & RAT_RE_M != 0)
                }
                RatReStep::TextStart => pos == 0,
                RatReStep::TextEnd => pos == text.len(),
                RatReStep::Word(wanted) => (is_word(pos) != (pos > 0 && is_word(pos - 1))) == *wanted,
                RatReStep::Save(i) => {
                    stack.push(RatReUndo::Set(*i, saved[*i]));
                    saved[*i] = Some(pos);
                    true
                }
                RatReStep::Again(n) => match (saved[2 * n], saved[2 * n + 1]) {
                    (Some(a), Some(b)) => {
                        let len = b - a;
                        let ok = pos + len <= text.len()
                            && (0..len).all(|i| self.fold(text[a + i]) == self.fold(text[pos + i]));
                        pos += len;
                        ok
                    }
                    _ => false,
                },
                RatReStep::Split(first, second) => {
                    stack.push(RatReUndo::Go(*second, pos));
                    at = *first;
                    continue;
                }
                RatReStep::Jump(to) => {
                    at = *to;
                    continue;
                }
                RatReStep::Unmark(i) => {
                    stack.push(RatReUndo::Set(marks + i, saved[marks + i]));
                    saved[marks + i] = None;
                    true
                }
                RatReStep::Loop { mark, out, .. } if saved[marks + mark] == Some(pos) => {
                    at = *out;
                    continue;
                }
                RatReStep::Loop { mark, out, greedy: true } => {
                    stack.push(RatReUndo::Go(*out, pos));
                    stack.push(RatReUndo::Set(marks + mark, saved[marks + mark]));
                    saved[marks + mark] = Some(pos);
                    true
                }
                RatReStep::Loop { mark, out, greedy: false } => {
                    stack.push(RatReUndo::Round(at + 1, pos, marks + mark));
                    at = *out;
                    continue;
                }
                RatReStep::Run { least, most } => {
                    let from = pos;
                    while pos - from < *most && text.get(pos).is_some_and(|c| self.matches_one(at + 1, *c)) {
                        pos += 1;
                    }
                    let ok = pos - from >= *least;
                    if ok && pos - from > *least {
                        stack.push(RatReUndo::Less(at + 2, from + least, pos - 1));
                    }
                    at += 1;
                    ok
                }
                RatReStep::Look { end, width, wanted } => {
                    let from = match width {
                        Some(w) if *w > pos => None,
                        Some(w) => Some(pos - w),
                        None => Some(pos),
                    };
                    let mut inner = saved.clone();
                    let found = from.is_some_and(|from| self.run(text, at + 1, from, &mut inner, false, None, &mut Vec::new()).is_some());
                    if found && *wanted {
                        for i in 0..saved.len() {
                            if saved[i] != inner[i] {
                                stack.push(RatReUndo::Set(i, saved[i]));
                                saved[i] = inner[i];
                            }
                        }
                    }
                    at = *end - 1;
                    found == *wanted
                }
            };
            if ok {
                at += 1;
                continue;
            }
            loop {
                match stack.pop()? {
                    RatReUndo::Go(a, p) => {
                        (at, pos) = (a, p);
                        break;
                    }
                    RatReUndo::Set(i, old) => saved[i] = old,
                    RatReUndo::Round(a, p, mark) => {
                        stack.push(RatReUndo::Set(mark, saved[mark]));
                        saved[mark] = Some(p);
                        (at, pos) = (a, p);
                        break;
                    }
                    RatReUndo::Less(a, least, p) => {
                        if p > least {
                            stack.push(RatReUndo::Less(a, least, p - 1));
                        }
                        (at, pos) = (a, p);
                        break;
                    }
                }
            }
        }
    }

    /// The first match from `from` on: the ends of all groups. `how`: 0 anywhere, 1 only at
    /// `from`, 2 all of the text.
    fn find(&self, text: &[char], from: usize, how: i64, not_empty_at: Option<usize>) -> Option<Vec<Option<usize>>> {
        let last = if how == 0 { text.len() } else { from };
        // After a failed try, `saved` is as before.
        let mut saved = vec![None; 2 * (self.groups + 1) + self.marks];
        let mut stack: Vec<RatReUndo> = Vec::with_capacity(64);
        for start in from..=last {
            if self.first.is_some_and(|at| !text.get(start).is_some_and(|c| self.matches_one(at, *c))) {
                continue;
            }
            let not_at = not_empty_at.filter(|at| *at == start);
            if let Some(end) = self.run(text, 0, start, &mut saved, how == 2, not_at, &mut stack) {
                (saved[0], saved[1]) = (Some(start), Some(end));
                saved.truncate(2 * (self.groups + 1));
                return Some(saved);
            }
        }
        None
    }
}

fn rat_re_compiled(pattern: &str, flags: i64) -> std::sync::Arc<RatRe> {
    type Known = std::collections::HashMap<(String, i64), std::sync::Arc<RatRe>>;
    thread_local!(static KNOWN: std::cell::RefCell<Known> = Default::default());
    // Most programs use one pattern many times.
    type Last = Option<(String, i64, std::sync::Arc<RatRe>)>;
    thread_local!(static LAST: std::cell::RefCell<Last> = Default::default());
    let last = LAST.with(|l| match &*l.borrow() {
        Some((p, f, re)) if p == pattern && *f == flags => Some(re.clone()),
        _ => None,
    });
    if let Some(re) = last {
        return re;
    }
    let key = (pattern.to_string(), flags);
    if let Some(re) = KNOWN.with(|k| k.borrow().get(&key).cloned()) {
        LAST.with(|l| *l.borrow_mut() = Some((key.0, flags, re.clone())));
        return re;
    }
    let text = pattern.chars().collect();
    let mut p = RatReParser { text, pos: 0, flags, groups: 0, names: Vec::new() };
    let node = p.either();
    if p.pos < p.text.len() {
        rat_re_fail("unbalanced parenthesis", p.pos);
    }
    let mut re = RatRe { steps: Vec::new(), groups: p.groups, marks: 0, names: p.names, flags: p.flags, ascii: Vec::new(), first: None };
    re.steps.push(RatReStep::Save(0));
    re.add(&node);
    re.steps.push(RatReStep::Found);
    re.prepare();
    let re = std::sync::Arc::new(re);
    KNOWN.with(|k| k.borrow_mut().insert(key, re.clone()));
    re
}

/// The positions of a match and its groups, and their texts.
type RatReMatch = (Vec<i64>, Vec<String>);

/// Calls `each` with the characters of `text` and the ends of the groups, for up to `most` matches,
/// or all of them if it is 0.
fn rat_re_each(re: &RatRe, text: &str, how: i64, most: i64, mut each: impl FnMut(&[char], &[Option<usize>])) {
    // Short texts use the same memory again.
    thread_local!(static CHARS: std::cell::RefCell<Vec<char>> = Default::default());
    let mut chars = CHARS.with(|c| std::mem::take(&mut *c.borrow_mut()));
    chars.clear();
    chars.extend(text.chars());
    let (mut from, mut last_end, mut count) = (0, None, 0);
    while most == 0 || count < most {
        let Some(found) = re.find(&chars, from, how, last_end) else { break };
        each(&chars, &found);
        count += 1;
        let Some((start, end)) = found[0].zip(found[1]) else { break };
        // Two empty matches can't be at the same place.
        (from, last_end) = (end, (start == end).then_some(end));
    }
    if chars.len() < 100_000 {
        CHARS.with(|c| *c.borrow_mut() = chars);
    }
}

fn rat_re_find(pattern: String, flags: i64, text: String, how: i64, most: i64) -> Vec<RatReMatch> {
    let re = rat_re_compiled(&pattern, flags);
    let mut out = Vec::new();
    rat_re_each(&re, &text, how, most, |chars, found| {
        let is_ascii = chars.len() == text.len();
        let part = |(a, b): (usize, usize)| match is_ascii {
            true => text[a..b].to_string(),
            false => chars[a..b].iter().collect(),
        };
        let spans = found.chunks(2).map(|e| e[0].zip(e[1]));
        let ends = spans.clone().flat_map(|span| span.map_or([-1, -1], |(a, b)| [a as i64, b as i64]));
        let texts = spans.clone().map(|span| span.map_or(String::new(), part));
        out.push((ends.collect(), texts.collect()));
    });
    out
}

fn rat_re_names(pattern: String, flags: i64) -> Vec<(String, i64)> {
    rat_re_compiled(&pattern, flags).names.iter().map(|(n, i)| (n.clone(), *i as i64)).collect()
}

fn rat_re_groups(pattern: String, flags: i64) -> i64 {
    rat_re_compiled(&pattern, flags).groups as i64
}

/// The part of `text` between two positions.
fn rat_re_between(text: String, ends: Vec<i64>) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    ends.chunks(2).map(|e| chars[e[0] as usize..(if e[1] < 0 { chars.len() } else { e[1] as usize })].iter().collect()).collect()
}

/// `re.sub`, and how many matches it replaced.
fn rat_re_sub(pattern: String, template: String, text: String, most: i64, flags: i64) -> (String, i64) {
    let re = rat_re_compiled(&pattern, flags);
    let parts = rat_re_template(&template, &re);
    let mut out = String::with_capacity(text.len());
    let (mut done, mut count) = (0, 0);
    let mut rest = None;
    rat_re_each(&re, &text, 0, most, |chars, found| {
        let (start, end) = (found[0].unwrap_or(0), found[1].unwrap_or(0));
        out.extend(&chars[done..start]);
        for part in &parts {
            match part {
                Ok(text) => out.push_str(text),
                Err(group) => {
                    if let Some((a, b)) = found[2 * group].zip(found[2 * group + 1]) {
                        out.extend(&chars[a..b]);
                    }
                }
            }
        }
        (done, count) = (end, count + 1);
        rest = Some(end);
    });
    match rest {
        None => (text, 0),
        Some(end) => {
            out.extend(text.chars().skip(end));
            (out, count)
        }
    }
}

/// The replacement text of `re.sub`: pieces of text, and the numbers of groups for `\1` and
/// `\g<name>`.
fn rat_re_template(template: &str, re: &RatRe) -> Vec<Result<String, usize>> {
    let mut p = RatReParser { text: template.chars().collect(), pos: 0, flags: 0, groups: 0, names: re.names.clone() };
    let mut parts = Vec::new();
    let mut out = String::new();
    while p.pos < p.text.len() {
        let at = p.pos;
        let c = p.next();
        if c != '\\' {
            out.push(c);
            continue;
        }
        let c = p.next();
        let group = match c {
            'g' if p.eat('<') => {
                let name = p.until('>');
                name.parse().unwrap_or_else(|_| p.named(&name, at))
            }
            '1'..='9' => {
                let more = p.peek().filter(|d| d.is_ascii_digit());
                p.pos += more.is_some() as usize;
                format!("{}{}", c, more.map_or(String::new(), |d| d.to_string())).parse().unwrap_or(0)
            }
            _ => {
                out.push(p.escaped_char(c));
                continue;
            }
        };
        if group > re.groups {
            rat_re_fail(&format!("invalid group reference {}", group), at + 1);
        }
        parts.push(Ok(std::mem::take(&mut out)));
        parts.push(Err(group));
    }
    parts.push(Ok(out));
    parts
}

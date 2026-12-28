// The module `argparse`: reads the arguments of a program, and writes its help.

const RAT_ARGS_HIDDEN: &str = "==SUPPRESS==";

#[derive(Clone, Default)]
struct RatArg {
    /// The place in the program that added this argument.
    site: i64,
    names: Vec<String>,
    dest: String,
    action: String,
    /// `str`, `int`, `float`, or the number of a function of the program.
    convert: String,
    type_name: Option<String>,
    /// `1` for exactly one value, else as in Python.
    nargs: String,
    required: bool,
    choices: Option<Vec<String>>,
    metavar: Option<Vec<String>>,
    help: Option<String>,
    /// The place whose default it has, and its text for the help.
    default_site: i64,
    default_shown: Option<String>,
    /// A default that the type still has to convert.
    default_text: Option<String>,
    const_text: Option<String>,
    version: Option<String>,
    /// The names of the commands and their parsers, and the lines for the help.
    commands: Vec<(String, usize)>,
    command_help: Vec<RatArg>,
    prog: String,
}

#[derive(Clone)]
struct RatArgGroup {
    title: Option<String>,
    description: Option<String>,
    items: Vec<usize>,
}

#[derive(Clone)]
struct RatArgChoice {
    required: bool,
    /// The group that it was made in.
    group: Option<usize>,
    items: Vec<usize>,
}

#[derive(Clone)]
struct RatArgParser {
    prog: String,
    usage: Option<String>,
    description: Option<String>,
    epilog: Option<String>,
    style: String,
    allow_abbrev: bool,
    args: Vec<RatArg>,
    groups: Vec<RatArgGroup>,
    either: Vec<RatArgChoice>,
    defaults: Vec<(String, i64, Option<String>)>,
    has_commands: bool,
}

#[derive(Clone)]
enum RatArgValue {
    Default(i64),
    /// The default of an argument, which its type converts only if nothing else is given.
    Waiting(usize),
    Given(RatArgGiven),
}

#[derive(Clone, Default)]
struct RatArgGiven {
    site: i64,
    sites: Vec<i64>,
    /// The numbers of the texts.
    rows: Vec<Vec<usize>>,
    is_const: bool,
    flag: bool,
}

struct RatArgText {
    text: String,
    convert: i64,
    /// Its place among the values that `convert` made.
    made: i64,
    name: String,
    parser: usize,
    has_choices: bool,
}

/// Why the program stops.
struct RatArgStop {
    text: String,
    is_error: bool,
}

#[derive(Default)]
struct RatArgRun {
    values: Vec<(String, RatArgValue)>,
    texts: Vec<RatArgText>,
    next: usize,
    extras: Vec<String>,
    stop: Option<RatArgStop>,
}

static RAT_ARG_PARSERS: std::sync::Mutex<Vec<RatArgParser>> = std::sync::Mutex::new(Vec::new());
static RAT_ARG_RUNS: std::sync::Mutex<Vec<Option<RatArgRun>>> = std::sync::Mutex::new(Vec::new());

fn rat_args_program() -> String {
    let own = std::env::args().next().unwrap_or_default();
    // `rat run app.rat` runs a file of another name.
    let script = std::env::var("RAT_SCRIPT").ok();
    let script = script.as_deref().and_then(|s| s.split_once('\n')).filter(|(bin, _)| *bin == own).map(|(_, s)| s.to_string());
    let path = script.unwrap_or(own);
    std::path::Path::new(&path).file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned())
}

fn rat_args_parser(
    prog: Option<String>,
    usage: Option<String>,
    description: Option<String>,
    epilog: Option<String>,
    style: String,
    add_help: bool,
    allow_abbrev: bool,
) -> i64 {
    let group = |title: &str| RatArgGroup { title: Some(title.to_string()), description: None, items: Vec::new() };
    let mut parser = RatArgParser {
        prog: prog.unwrap_or_else(rat_args_program),
        usage,
        description,
        epilog,
        style,
        allow_abbrev,
        args: Vec::new(),
        groups: vec![group("positional arguments"), group("options")],
        either: Vec::new(),
        defaults: Vec::new(),
        has_commands: false,
    };
    if add_help {
        parser.add(None, None, RatArg {
            names: vec!["-h".to_string(), "--help".to_string()],
            dest: RAT_ARGS_HIDDEN.to_string(),
            action: "help".to_string(),
            nargs: "0".to_string(),
            help: Some("show this help message and exit".to_string()),
            default_shown: Some(RAT_ARGS_HIDDEN.to_string()),
            ..RatArg::default()
        });
    }
    let mut all = rat_lock(&RAT_ARG_PARSERS);
    all.push(parser);
    all.len() as i64 - 1
}

fn rat_args_with<T>(parser: i64, f: impl FnOnce(&mut RatArgParser) -> T) -> T {
    let mut all = rat_lock(&RAT_ARG_PARSERS);
    f(&mut all[parser as usize])
}

/// `spec` has the action, the type, its name, the number of values and the variable's name.
#[allow(clippy::too_many_arguments)]
fn rat_args_add(
    (parser, group, either): (i64, i64, i64),
    site: i64,
    names: Vec<String>,
    spec: Vec<String>,
    required: bool,
    choices: Option<Vec<String>>,
    metavar: Option<Vec<String>>,
    help: Option<String>,
    default_shown: Option<String>,
    default_text: Option<String>,
    const_text: Option<String>,
    version: Option<String>,
) {
    let [action, convert, type_name, nargs, dest] = <[String; 5]>::try_from(spec).unwrap_or_default();
    let is_option = names.iter().any(|n| n.starts_with('-'));
    let mut names = if is_option { names } else { Vec::new() };
    if action == "boolean" {
        names = names.into_iter().flat_map(|n| {
            let no = n.strip_prefix("--").map(|n| format!("--no-{}", n));
            std::iter::once(n).chain(no)
        }).collect();
    }
    let arg = RatArg {
        site,
        required: if is_option { required } else { !matches!(nargs.as_str(), "?" | "*" | "...") },
        names,
        dest,
        action,
        convert,
        type_name: (!type_name.is_empty()).then_some(type_name),
        nargs,
        choices,
        metavar,
        help,
        default_site: site,
        default_shown: default_shown.or(default_text.clone()),
        default_text,
        const_text,
        version,
        ..RatArg::default()
    };
    let index = |i: i64| usize::try_from(i).ok();
    let problem = rat_args_with(parser, |p| {
        let mut taken = arg.names.iter().filter(|n| p.option(n).is_some()).peekable();
        if taken.peek().is_some() {
            let taken: Vec<&str> = taken.map(|n| n.as_str()).collect();
            let s = if taken.len() == 1 { "" } else { "s" };
            return Some(format!("argument {}: conflicting option string{}: {}", arg.shown_name().unwrap_or_default(), s, taken.join(", ")));
        }
        p.add(index(group), index(either), arg);
        None
    });
    if let Some(problem) = problem {
        rat_raise("ValueError", problem);
    }
}

fn rat_args_group(parser: i64, title: Option<String>, description: Option<String>) -> i64 {
    rat_args_with(parser, |p| {
        p.groups.push(RatArgGroup { title, description, items: Vec::new() });
        p.groups.len() as i64 - 1
    })
}

fn rat_args_either(parser: i64, group: i64, required: bool) -> i64 {
    rat_args_with(parser, |p| {
        p.either.push(RatArgChoice { required, group: usize::try_from(group).ok(), items: Vec::new() });
        p.either.len() as i64 - 1
    })
}

#[allow(clippy::too_many_arguments)]
fn rat_args_commands(
    parser: i64,
    site: i64,
    dest: Option<String>,
    required: bool,
    help: Option<String>,
    metavar: Option<String>,
    title: Option<String>,
    description: Option<String>,
    prog: Option<String>,
) -> i64 {
    let found = rat_args_with(parser, |p| {
        if std::mem::replace(&mut p.has_commands, true) {
            return None;
        }
        let mut group = None;
        if title.is_some() || description.is_some() {
            p.groups.push(RatArgGroup { title: title.or(Some("subcommands".to_string())), description, items: Vec::new() });
            group = Some(p.groups.len() - 1);
        }
        let prog = prog.unwrap_or_else(|| {
            let places: Vec<usize> = (0..p.args.len()).filter(|i| p.args[*i].names.is_empty()).collect();
            p.usage_text(&places, "", true).trim().to_string()
        });
        p.add(group, None, RatArg {
            site,
            default_site: site,
            dest: dest.unwrap_or(RAT_ARGS_HIDDEN.to_string()),
            action: "commands".to_string(),
            convert: "str".to_string(),
            nargs: "A...".to_string(),
            required,
            metavar: metavar.map(|m| vec![m]),
            help,
            prog,
            ..RatArg::default()
        });
        Some(p.args.len() as i64 - 1)
    });
    found.unwrap_or_else(|| rat_raise("ValueError", "cannot have multiple subparser arguments".to_string()))
}

fn rat_args_command_prog(parser: i64, commands: i64, name: String) -> String {
    rat_args_with(parser, |p| format!("{} {}", p.args[commands as usize].prog, name))
}

fn rat_args_command(parser: i64, commands: i64, name: String, new: i64, aliases: Vec<String>, help: Option<String>) {
    let problem = rat_args_with(parser, |p| {
        let action = &mut p.args[commands as usize];
        for (i, n) in std::iter::once(&name).chain(&aliases).enumerate() {
            if action.commands.iter().any(|(c, _)| c == n) {
                return Some(format!("conflicting subparser{}: {}", if i == 0 { "" } else { " alias" }, n));
            }
        }
        if let Some(help) = help {
            let mut shown = name.clone();
            if !aliases.is_empty() {
                shown += &format!(" ({})", aliases.join(", "));
            }
            action.command_help.push(RatArg {
                dest: name.clone(),
                nargs: "1".to_string(),
                metavar: Some(vec![shown]),
                help: Some(help),
                ..RatArg::default()
            });
        }
        action.commands.extend(std::iter::once(name).chain(aliases).map(|n| (n, new as usize)));
        None
    });
    if let Some(problem) = problem {
        rat_raise("ValueError", problem);
    }
}

/// Adds the arguments of `parents` to `parser`.
fn rat_args_parents(parser: i64, parents: Vec<i64>) {
    for parent in parents {
        let parent = rat_args_with(parent, |p| p.clone());
        let problem = rat_args_with(parser, |p| {
            let mut groups = Vec::new();
            for g in &parent.groups {
                let same = p.groups.iter().position(|own| own.title == g.title);
                groups.push(same.unwrap_or_else(|| {
                    p.groups.push(RatArgGroup { items: Vec::new(), ..g.clone() });
                    p.groups.len() - 1
                }));
            }
            let first = p.either.len();
            p.either.extend(parent.either.iter().map(|e| RatArgChoice {
                required: e.required,
                group: e.group.map(|g| groups[g]),
                items: Vec::new(),
            }));
            for (i, arg) in parent.args.iter().enumerate() {
                if let Some(name) = arg.names.iter().find(|n| p.option(n).is_some()) {
                    let all: Vec<&str> = arg.names.iter().filter(|n| p.option(n).is_some()).map(|n| n.as_str()).collect();
                    let s = if all.len() == 1 { "" } else { "s" };
                    let shown = arg.shown_name().unwrap_or(name.clone());
                    return Some(format!("argument {}: conflicting option string{}: {}", shown, s, all.join(", ")));
                }
                let group = parent.groups.iter().position(|g| g.items.contains(&i)).map(|g| groups[g]);
                let either = parent.either.iter().position(|e| e.items.contains(&i)).map(|e| first + e);
                p.add(group, either, arg.clone());
            }
            p.defaults.extend(parent.defaults.iter().cloned());
            None
        });
        if let Some(problem) = problem {
            rat_raise("ValueError", problem);
        }
    }
}

fn rat_args_default(parser: i64, site: i64, name: String, shown: Option<String>, text: Option<String>) {
    rat_args_with(parser, |p| {
        for arg in p.args.iter_mut().filter(|a| a.dest == name) {
            arg.default_site = site;
            arg.default_shown = shown.clone();
            arg.default_text = text.clone();
        }
        p.defaults.retain(|(n, ..)| *n != name);
        p.defaults.push((name, site, text));
    });
}

/// The part of `text % names`, for the names that `value` knows.
fn rat_args_fill(text: &str, value: impl Fn(&str) -> Option<String>) -> String {
    let bad = || -> ! { rat_raise("ValueError", format!("badly formed help string: {}", rat_repr_str(text))) };
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('%') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        if let Some(after) = rest.strip_prefix('%') {
            out.push('%');
            rest = after;
            continue;
        }
        let Some((name, after)) = rest.strip_prefix('(').and_then(|r| r.split_once(')')) else { bad() };
        let Some(value) = value(name) else { bad() };
        match after.chars().next() {
            Some('s' | 'd') => out.push_str(&value),
            Some('r') => out.push_str(&rat_repr_str(&value)),
            _ => bad(),
        }
        rest = &after[1..];
    }
    out + rest
}

/// Splits text into the parts that a line can end after.
fn rat_args_parts(text: &str) -> Vec<Vec<char>> {
    let is_letter = |c: Option<&char>| c.is_some_and(|c| (c.is_alphanumeric() && !c.is_numeric()) || *c == '_');
    let mut parts = Vec::new();
    for word in text.split_ascii_whitespace() {
        if !parts.is_empty() {
            parts.push(vec![' ']);
        }
        let w: Vec<char> = word.chars().collect();
        let back = |i: usize, n: usize| i.checked_sub(n).and_then(|i| w.get(i));
        let (mut start, mut i) = (0, 0);
        while i < w.len() {
            if w[i] != '-' {
                i += 1;
                continue;
            }
            let end = (i..w.len()).find(|j| w[*j] != '-').unwrap_or(w.len());
            let is_word = |c: Option<&char>| c.is_some_and(|c| c.is_alphanumeric() || *c == '_');
            if end - i >= 2 {
                // A dash between two words: `one--two`
                if back(i, 1).is_some_and(|c| is_word(Some(c)) || "!\"'&.,?".contains(*c)) && is_word(w.get(end)) {
                    parts.push(w[start..i].to_vec());
                    parts.push(w[i..end].to_vec());
                    start = end;
                }
                i = end;
                continue;
            }
            let before = is_letter(back(i, 1))
                && (is_letter(back(i, 2)) || back(i, 2) == Some(&'-') && is_letter(back(i, 3)));
            let after = is_letter(w.get(i + 1))
                && (is_letter(w.get(i + 2)) || w.get(i + 2) == Some(&'-') && is_letter(w.get(i + 3)));
            i += 1;
            if before && after && i > start {
                parts.push(w[start..i].to_vec());
                start = i;
            }
        }
        parts.push(w[start..].to_vec());
    }
    parts
}

fn rat_args_wrap(text: &str, width: usize) -> Vec<String> {
    let mut parts: std::collections::VecDeque<Vec<char>> = rat_args_parts(text).into();
    let mut lines = Vec::new();
    while !parts.is_empty() {
        let mut line: Vec<char> = Vec::new();
        if !lines.is_empty() && parts[0] == [' '] {
            parts.pop_front();
        }
        while parts.front().is_some_and(|p| line.len() + p.len() <= width) {
            line.extend(parts.pop_front().unwrap_or_default());
        }
        if let Some(long) = parts.front_mut().filter(|p| p.len() > width) {
            let room = width.saturating_sub(line.len()).max(1);
            let dash = long[..room].iter().rposition(|c| *c == '-').filter(|d| *d > 0 && long[..*d].iter().any(|c| *c != '-'));
            line.extend(long.drain(..dash.map_or(room, |d| d + 1)));
        }
        if line.last() == Some(&' ') {
            line.pop();
        }
        if !line.is_empty() {
            lines.push(line.into_iter().collect());
        }
    }
    lines
}

#[cfg(unix)]
fn rat_args_terminal() -> Option<usize> {
    extern "C" {
        fn ioctl(fd: i32, request: std::ffi::c_ulong, ...) -> i32;
    }
    let request = if cfg!(any(target_os = "linux", target_os = "android")) { 0x5413 } else { 0x4008_7468 };
    let mut size = [0u16; 4];
    // SAFETY: the system writes the four numbers of the size to `size`.
    let done = unsafe { ioctl(1, request, size.as_mut_ptr()) };
    (done == 0 && size[1] > 0).then_some(size[1] as usize)
}

#[cfg(not(unix))]
fn rat_args_terminal() -> Option<usize> {
    None
}

/// How wide the help can be.
fn rat_args_width() -> usize {
    let set = std::env::var("COLUMNS").ok().and_then(|c| c.trim().parse::<usize>().ok()).filter(|c| *c > 0);
    set.or_else(rat_args_terminal).unwrap_or(80).saturating_sub(2)
}

impl RatArg {
    /// How messages call it.
    fn shown_name(&self) -> Option<String> {
        if !self.names.is_empty() {
            return Some(self.names.join("/"));
        }
        if let Some(m) = self.metavar.as_ref().filter(|m| m[0] != RAT_ARGS_HIDDEN) {
            return Some(match m.as_slice() {
                [one] => one.clone(),
                [a, b] if matches!(self.nargs.as_str(), "*" | "+") => format!("{}[, {}]", a, b),
                all => all.join(", "),
            });
        }
        if self.dest != RAT_ARGS_HIDDEN {
            return Some(self.dest.clone());
        }
        self.all_choices().map(|c| format!("{{{}}}", c.join(",")))
    }

    fn all_choices(&self) -> Option<Vec<String>> {
        if self.action == "commands" {
            return Some(self.commands.iter().map(|(n, _)| n.clone()).collect());
        }
        self.choices.clone()
    }

    /// `n` names for its values.
    fn metavars(&self, n: usize) -> Vec<String> {
        if let Some(m) = &self.metavar {
            return if m.len() == 1 { vec![m[0].clone(); n] } else { m.clone() };
        }
        let one = match self.all_choices() {
            Some(c) => format!("{{{}}}", c.join(",")),
            None if self.names.is_empty() => self.dest.clone(),
            None => self.dest.to_uppercase(),
        };
        vec![one; n]
    }

    fn values_text(&self) -> String {
        match self.nargs.as_str() {
            "1" => self.metavars(1).join(" "),
            "?" => format!("[{}]", self.metavars(1).join(" ")),
            "*" => match self.metavars(1).as_slice() {
                [a, b] => format!("[{} [{} ...]]", a, b),
                all => format!("[{} ...]", all.join(" ")),
            },
            "+" => {
                let m = self.metavars(2);
                format!("{} [{} ...]", m[0], m[m.len() - 1])
            }
            "..." => "...".to_string(),
            "A..." => format!("{} ...", self.metavars(1).join(" ")),
            n => self.metavars(self.count_of(n)).join(" "),
        }
    }

    /// The number of values in `=2`.
    fn count_of(&self, n: &str) -> usize {
        n.trim_start_matches('=').parse().unwrap_or(0)
    }

    fn takes_nothing(&self) -> bool {
        self.nargs == "0"
    }

    fn is_shown(&self) -> bool {
        self.help.as_deref() != Some(RAT_ARGS_HIDDEN)
    }

    /// The start of its line in the help.
    fn invocation(&self) -> String {
        if self.names.is_empty() {
            return self.metavars(1).join(" ");
        }
        let names = self.names.join(", ");
        if self.takes_nothing() { names } else { format!("{} {}", names, self.values_text()) }
    }

    /// What it matches in the pattern of the arguments: sets of kinds, with how many of each.
    fn pattern(&self) -> Vec<(&'static str, usize, usize)> {
        const MANY: usize = usize::MAX;
        if !self.names.is_empty() {
            return match self.nargs.as_str() {
                "0" => vec![],
                "1" => vec![("A", 1, 1)],
                "?" => vec![("A", 0, 1)],
                "*" => vec![("A", 0, MANY)],
                "+" => vec![("A", 1, MANY)],
                "..." => vec![("AO", 0, MANY)],
                n => vec![("AO", self.count_of(n), self.count_of(n))],
            };
        }
        match self.nargs.as_str() {
            "1" => vec![("-", 0, MANY), ("A", 1, 1), ("-", 0, MANY)],
            "?" => vec![("-", 0, MANY), ("A", 0, 1), ("-", 0, MANY)],
            "*" => vec![("-A", 0, MANY)],
            "+" => vec![("-", 0, MANY), ("A", 1, 1), ("A-", 0, MANY)],
            "..." => vec![("-AO", 0, MANY)],
            "A..." => vec![("-", 0, MANY), ("A", 1, 1), ("-AO", 0, MANY)],
            n => {
                let mut all: Vec<_> = (0..self.count_of(n)).flat_map(|_| [("-", 0, MANY), ("A", 1, 1)]).collect();
                all.push(("-", 0, MANY));
                all
            }
        }
    }
}

/// The lengths of the parts of `text` that the groups in `wanted` match, or None.
fn rat_args_match(wanted: &[Vec<(&str, usize, usize)>], text: &[u8]) -> Option<Vec<usize>> {
    fn from(flat: &[(usize, &str, usize, usize)], text: &[u8], lengths: &mut Vec<usize>) -> bool {
        let Some(((group, set, least, most), rest)) = flat.split_first() else { return true };
        let most = text.iter().take(*most).take_while(|c| set.as_bytes().contains(c)).count();
        for n in (*least..=most).rev() {
            lengths[*group] += n;
            if from(rest, &text[n..], lengths) {
                return true;
            }
            lengths[*group] -= n;
        }
        false
    }
    let flat: Vec<_> = wanted.iter().enumerate().flat_map(|(i, g)| g.iter().map(move |(s, a, b)| (i, *s, *a, *b))).collect();
    let mut lengths = vec![0; wanted.len()];
    from(&flat, text, &mut lengths).then_some(lengths)
}

/// An option that an argument can mean: its place, its name, `=` and what follows.
type RatArgOption = (Option<usize>, String, Option<String>, Option<String>);

impl RatArgParser {
    fn add(&mut self, group: Option<usize>, either: Option<usize>, mut arg: RatArg) {
        let i = self.args.len();
        let group = group.or(either.and_then(|e| self.either[e].group)).unwrap_or(!arg.names.is_empty() as usize);
        self.groups[group].items.push(i);
        if let Some(e) = either {
            self.either[e].items.push(i);
        }
        if let Some((_, site, text)) = self.defaults.iter().find(|(n, ..)| *n == arg.dest) {
            if arg.default_shown.is_none() {
                arg.default_site = *site;
                arg.default_text = text.clone();
                arg.default_shown = text.clone();
            }
        }
        self.args.push(arg);
    }

    fn option(&self, name: &str) -> Option<usize> {
        self.args.iter().position(|a| a.names.iter().any(|n| n == name))
    }

    /// The parts of the usage, and how many of them are options.
    fn usage_parts(&self, items: &[usize]) -> (Vec<String>, usize) {
        let mut left: Vec<usize> = items.iter().copied().filter(|i| self.args[*i].is_shown()).collect();
        let in_order = left.clone();
        let mut take = |i: usize| left.iter().position(|l| *l == i).map(|at| left.remove(at)).is_some();
        let is_option = |i: usize| !self.args[i].names.is_empty();
        let either = |i: usize| self.either.iter().rfind(|e| e.items.contains(&i));
        let mut places = Vec::new();
        for i in in_order.iter().copied().filter(|i| !is_option(*i)) {
            take(i);
            let mut all = Vec::new();
            if let Some(e) = either(i) {
                all.extend(e.items.iter().copied().filter(|o| is_option(*o) && take(*o)));
            }
            all.push(i);
            places.push((either(i).is_some_and(|e| e.required), all));
        }
        let mut options = Vec::new();
        for i in in_order.iter().copied().filter(|i| is_option(*i)) {
            if !take(i) {
                continue;
            }
            let mut all = vec![i];
            if let Some(e) = either(i) {
                all.extend(e.items.iter().copied().filter(|o| is_option(*o) && take(*o)));
            }
            options.push((either(i).is_some_and(|e| e.required), all));
        }
        let mut parts: Vec<String> = Vec::new();
        let mut first_place = None;
        let count = options.len();
        for (n, (required, all)) in options.into_iter().chain(places).enumerate() {
            let start = parts.len();
            if n == count {
                first_place = Some(start);
            }
            let is_group = all.len() > 1;
            for i in all {
                let arg = &self.args[i];
                let mut part = if arg.names.is_empty() {
                    let part = arg.values_text();
                    match part.strip_prefix('[').and_then(|p| p.strip_suffix(']')).filter(|_| is_group) {
                        Some(inner) => inner.to_string(),
                        None => part,
                    }
                } else if arg.action == "boolean" {
                    arg.names.join(" | ")
                } else if arg.takes_nothing() {
                    arg.names[0].clone()
                } else {
                    format!("{} {}", arg.names[0], arg.values_text())
                };
                if !arg.names.is_empty() && !(arg.required || required || is_group) {
                    part = format!("[{}]", part);
                }
                parts.push(part);
            }
            if is_group {
                let (open, close) = if required { ('(', ')') } else { ('[', ']') };
                parts[start].insert(0, open);
                let last = parts.len() - 1;
                parts[start..last].iter_mut().for_each(|p| p.push_str(" |"));
                parts[last].push(close);
            }
        }
        let first_place = first_place.unwrap_or(parts.len());
        (parts, first_place)
    }

    fn usage_text(&self, items: &[usize], prefix: &str, is_own: bool) -> String {
        if let Some(usage) = self.usage.as_ref().filter(|_| !is_own) {
            if usage == RAT_ARGS_HIDDEN {
                return String::new();
            }
            return format!("{}{}\n\n", prefix, rat_args_fill(usage, |n| (n == "prog").then(|| self.prog.clone())));
        }
        let len = |s: &str| s.chars().count();
        let (parts, first_place) = self.usage_parts(items);
        let mut usage = std::iter::once(self.prog.clone()).chain(parts.iter().cloned()).filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ");
        let width = rat_args_width();
        if len(prefix) + len(&usage) > width && !items.is_empty() {
            let lines_of = |parts: &[String], indent: usize, first: Option<usize>| {
                let mut lines: Vec<String> = Vec::new();
                let mut line: Vec<&str> = Vec::new();
                let start = indent as i64 - 1;
                let mut used = first.map_or(start, |p| p as i64 - 1);
                for part in parts {
                    let n = len(part) as i64;
                    if used + 1 + n > width as i64 && !line.is_empty() {
                        lines.push(" ".repeat(indent) + &line.join(" "));
                        line.clear();
                        used = start;
                    }
                    line.push(part);
                    used += n + 1;
                }
                if !line.is_empty() {
                    lines.push(" ".repeat(indent) + &line.join(" "));
                }
                if let (Some(_), Some(l)) = (first, lines.first_mut()) {
                    l.drain(..indent);
                }
                lines
            };
            let (options, places) = parts.split_at(first_place);
            let with_prog = |parts: &[String]| [&[self.prog.clone()], parts].concat();
            let lines = if (len(prefix) + len(&self.prog)) as f64 <= 0.75 * width as f64 {
                let indent = len(prefix) + len(&self.prog) + 1;
                if !options.is_empty() {
                    let mut lines = lines_of(&with_prog(options), indent, Some(len(prefix)));
                    lines.extend(lines_of(places, indent, None));
                    lines
                } else if !places.is_empty() {
                    lines_of(&with_prog(places), indent, Some(len(prefix)))
                } else {
                    vec![self.prog.clone()]
                }
            } else {
                let indent = len(prefix);
                let mut lines = lines_of(&parts, indent, None);
                if lines.len() > 1 {
                    lines = lines_of(options, indent, None);
                    lines.extend(lines_of(places, indent, None));
                }
                lines.insert(0, self.prog.clone());
                lines
            };
            usage = lines.join("\n");
        }
        format!("{}{}\n\n", prefix, usage)
    }

    fn usage_line(&self) -> String {
        let all: Vec<usize> = (0..self.args.len()).collect();
        rat_args_trim(&self.usage_text(&all, "usage: ", false))
    }

    fn has_style(&self, style: &str) -> bool {
        self.style.split('+').any(|s| s == style)
    }

    /// A paragraph of the help.
    fn paragraph(&self, text: &str, indent: usize) -> String {
        if text == RAT_ARGS_HIDDEN {
            return String::new();
        }
        let filled = if text.contains("%(prog)") {
            rat_args_fill(text, |n| (n == "prog").then(|| self.prog.clone()))
        } else {
            text.to_string()
        };
        let space = " ".repeat(indent);
        let body = if self.has_style("RawDescriptionHelpFormatter") || self.has_style("RawTextHelpFormatter") {
            filled.split_inclusive('\n').map(|l| space.clone() + l).collect::<String>()
        } else {
            let width = rat_args_width().saturating_sub(indent).max(11);
            // The text is as wide as `width`, with the indent.
            let lines = rat_args_wrap(&filled, width.saturating_sub(indent).max(1));
            lines.iter().map(|l| space.clone() + l).collect::<Vec<_>>().join("\n")
        };
        body + "\n\n"
    }

    fn help_of(&self, arg: &RatArg) -> Option<String> {
        let mut help = arg.help.clone();
        if self.has_style("ArgumentDefaultsHelpFormatter") {
            let mut text = help.unwrap_or_default();
            let is_hidden = arg.default_shown.as_deref() == Some(RAT_ARGS_HIDDEN);
            let takes_default = !arg.names.is_empty() || matches!(arg.nargs.as_str(), "?" | "*");
            // Python adds this only to what has a help text.
            if !text.contains("%(default)") && !is_hidden && !arg.required && takes_default {
                text.push_str(" (default: %(default)s)");
            }
            help = arg.help.as_ref().map(|_| text);
        }
        let help = help.filter(|h| !h.trim().is_empty())?;
        let or_none = |v: &Option<String>| Some(v.clone().unwrap_or("None".to_string()));
        Some(rat_args_fill(&help, |name| match name {
            "prog" => Some(self.prog.clone()),
            "default" => or_none(&arg.default_shown).filter(|d| d != RAT_ARGS_HIDDEN),
            "dest" => Some(arg.dest.clone()),
            "type" => or_none(&arg.type_name),
            "metavar" => or_none(&arg.metavar.as_ref().map(|m| m.join(" "))),
            "choices" => or_none(&arg.all_choices().map(|c| c.join(", "))),
            "const" => or_none(&arg.const_text),
            "nargs" => Some(match arg.nargs.as_str() {
                "1" => "None".to_string(),
                n => n.trim_start_matches('=').to_string(),
            }),
            "required" => Some(if arg.required { "True" } else { "False" }.to_string()),
            "help" => arg.help.clone(),
            _ => None,
        }))
    }

    fn arg_lines(&self, arg: &RatArg, indent: usize, position: usize, out: &mut String) {
        let help_width = rat_args_width().saturating_sub(position).max(11);
        let room = position as i64 - indent as i64 - 2;
        let start = arg.invocation();
        let space = " ".repeat(indent);
        let len = start.chars().count() as i64;
        let mut first = position;
        let has_help = arg.help.as_ref().is_some_and(|h| !h.is_empty());
        let mut is_open = false;
        if has_help && len <= room {
            out.push_str(&format!("{}{}{}  ", space, start, " ".repeat((room - len) as usize)));
            first = 0;
            is_open = true;
        } else {
            out.push_str(&format!("{}{}\n", space, start));
        }
        match self.help_of(arg) {
            Some(help) => {
                let lines: Vec<String> = if self.has_style("RawTextHelpFormatter") {
                    help.lines().map(|l| l.to_string()).collect()
                } else {
                    rat_args_wrap(&help, help_width)
                };
                for (i, line) in lines.iter().enumerate() {
                    out.push_str(&format!("{}{}\n", " ".repeat(if i == 0 { first } else { position }), line));
                }
            }
            None if is_open => out.push('\n'),
            None => {}
        }
        for command in &arg.command_help {
            if command.is_shown() {
                self.arg_lines(command, indent + 2, position, out);
            }
        }
    }

    fn help(&self) -> String {
        let all: Vec<usize> = (0..self.args.len()).collect();
        let mut out = self.usage_text(&all, "usage: ", false);
        if let Some(d) = &self.description {
            out.push_str(&self.paragraph(d, 0));
        }
        let shown = |g: &RatArgGroup| g.items.iter().map(|i| &self.args[*i]).filter(|a| a.is_shown()).collect::<Vec<_>>();
        let mut longest = 0;
        for arg in self.groups.iter().flat_map(shown) {
            longest = longest.max(arg.invocation().chars().count() + 2);
            for command in &arg.command_help {
                longest = longest.max(command.invocation().chars().count() + 4);
            }
        }
        let position = (longest + 2).min(24.min(rat_args_width().saturating_sub(20).max(4)));
        for g in &self.groups {
            let mut body = g.description.as_ref().map_or(String::new(), |d| self.paragraph(d, 2));
            for arg in shown(g) {
                self.arg_lines(arg, 2, position, &mut body);
            }
            if !body.is_empty() {
                let title = g.title.as_ref().filter(|t| *t != RAT_ARGS_HIDDEN).map_or(String::new(), |t| format!("{}:\n", t));
                out.push_str(&format!("\n{}{}\n", title, body));
            }
        }
        if let Some(e) = &self.epilog {
            out.push_str(&self.paragraph(e, 0));
        }
        rat_args_trim(&out)
    }

    /// The options that `text` can mean, or None if it is no option.
    fn options_for(&self, text: &str) -> Option<Vec<RatArgOption>> {
        if !text.starts_with('-') {
            return None;
        }
        if let Some(i) = self.option(text) {
            return Some(vec![(Some(i), text.to_string(), None, None)]);
        }
        if text.chars().count() == 1 {
            return None;
        }
        let split = text.split_once('=');
        if let Some((name, value)) = split {
            if let Some(i) = self.option(name) {
                return Some(vec![(Some(i), name.to_string(), Some("=".to_string()), Some(value.to_string()))]);
            }
        }
        let (start, value) = split.map_or((text, None), |(n, v)| (n, Some(v.to_string())));
        let sign = value.as_ref().map(|_| "=".to_string());
        let is_long = text.starts_with("--");
        let short: String = text.chars().take(2).collect();
        let mut found = Vec::new();
        for (i, arg) in self.args.iter().enumerate() {
            for name in &arg.names {
                if !is_long && *name == short {
                    found.push((Some(i), name.clone(), Some(String::new()), Some(text[short.len()..].to_string())));
                } else if self.allow_abbrev && name.starts_with(start) {
                    found.push((Some(i), name.clone(), sign.clone(), value.clone()));
                }
            }
        }
        if !found.is_empty() {
            return Some(found);
        }
        let is_negative = |t: &str| {
            let t = t.strip_prefix('-').unwrap_or("x").as_bytes();
            let digits = |d: &[u8]| !d.is_empty() && d[0].is_ascii_digit() && d.iter().all(|c| c.is_ascii_digit() || *c == b'_');
            match t.iter().position(|c| *c == b'.') {
                Some(dot) => (dot == 0 || digits(&t[..dot])) && digits(&t[dot + 1..]),
                None => digits(t),
            }
        };
        if is_negative(text) && !self.args.iter().flat_map(|a| &a.names).any(|n| is_negative(n)) || text.contains(' ') {
            return None;
        }
        Some(vec![(None, text.to_string(), None, None)])
    }
}

fn rat_args_trim(text: &str) -> String {
    let mut out = String::new();
    let mut breaks = 0;
    for c in text.trim_matches('\n').chars() {
        breaks = if c == '\n' { breaks + 1 } else { 0 };
        if breaks <= 2 {
            out.push(c);
        }
    }
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

fn rat_args_error(parser: &RatArgParser, message: &str) -> RatArgStop {
    RatArgStop { text: format!("{}{}: error: {}\n", parser.usage_line(), parser.prog, message), is_error: true }
}

impl RatArgRun {
    fn set(&mut self, values: &mut Vec<(String, RatArgValue)>, name: &str, value: RatArgValue) {
        match values.iter_mut().find(|(n, _)| n == name) {
            Some((_, v)) => *v = value,
            None => values.push((name.to_string(), value)),
        }
    }

    /// Checks a text and notes it, for the functions of the program to convert.
    fn convert(&mut self, (all, at): (&[RatArgParser], usize), arg: &RatArg, text: &str, has_choices: bool) -> Result<usize, RatArgStop> {
        let name = arg.shown_name().unwrap_or_default();
        let fail = |message: String| Err(rat_args_error(&all[at], &format!("argument {}: {}", name, message)));
        let shown = match arg.convert.as_str() {
            "int" => match rat_parse_int_or(text) {
                Ok(n) => n.to_string(),
                Err(_) if rat_number_text(text).is_some_and(|t| !t.is_empty() && t.trim_start_matches(['+', '-']).bytes().all(|b| b.is_ascii_digit())) => {
                    return fail(format!("the int value is too large: {}", rat_repr_str(text)));
                }
                Err(_) => return fail(format!("invalid int value: {}", rat_repr_str(text))),
            },
            "float" => match rat_parse_float_or(text) {
                Ok(x) => format!("{:?}", x),
                Err(_) => return fail(format!("invalid float value: {}", rat_repr_str(text))),
            },
            _ => text.to_string(),
        };
        let convert = arg.convert.parse::<i64>().unwrap_or(-1);
        if let Some(choices) = arg.all_choices().filter(|_| has_choices && convert < 0) {
            let is_same = |c: &String| match arg.convert.as_str() {
                "float" => c.parse::<f64>().ok() == shown.parse().ok(),
                _ => *c == shown,
            };
            if !choices.iter().any(is_same) {
                let all: Vec<String> = choices.iter().map(|c| rat_repr_str(c)).collect();
                return fail(format!("invalid choice: {} (choose from {})", rat_repr_str(&shown), all.join(", ")));
            }
        }
        let made = self.texts.iter().filter(|t| t.convert == convert).count() as i64;
        self.texts.push(RatArgText { text: text.to_string(), convert, made, name, parser: at, has_choices });
        Ok(self.texts.len() - 1)
    }

    fn take(
        &mut self,
        (all, at): (&[RatArgParser], usize),
        values: &mut Vec<(String, RatArgValue)>,
        extras: &mut Vec<String>,
        (i, args, option): (usize, &[String], &str),
    ) -> Result<(), RatArgStop> {
        let parser = &all[at];
        let arg = &parser.args[i];
        let mut given = RatArgGiven { site: arg.site, sites: vec![arg.site], ..RatArgGiven::default() };
        match arg.action.as_str() {
            "help" => return Err(RatArgStop { text: parser.help(), is_error: false }),
            "version" => {
                let text = parser.paragraph(arg.version.as_deref().unwrap_or_default(), 0);
                return Err(RatArgStop { text: rat_args_trim(&text), is_error: false });
            }
            "store_true" | "store_false" => given.flag = arg.action == "store_true",
            "boolean" => given.flag = !option.starts_with("--no-"),
            "store_const" | "append_const" => given.is_const = true,
            "commands" => {
                let row = vec![self.convert((all, at), arg, &args[0], true)?];
                if arg.dest != RAT_ARGS_HIDDEN {
                    given.rows = vec![row];
                    self.set(values, &arg.dest, RatArgValue::Given(given));
                }
                let next = arg.commands.iter().find(|(n, _)| *n == args[0]).map_or(at, |(_, p)| *p);
                let (inner, left) = self.parse(all, next, &args[1..])?;
                for (name, value) in inner {
                    self.set(values, &name, value);
                }
                extras.extend(left);
                return Ok(());
            }
            _ => {
                let mut row = Vec::new();
                match (args, arg.nargs.as_str()) {
                    ([], "?") if !arg.names.is_empty() => match &arg.const_text {
                        Some(text) => row.push(self.convert((all, at), arg, text, false)?),
                        None => given.is_const = true,
                    },
                    ([], "?") => match &arg.default_text {
                        Some(text) => row.push(self.convert((all, at), arg, text, false)?),
                        None => {
                            self.set(values, &arg.dest, RatArgValue::Default(arg.default_site));
                            return Ok(());
                        }
                    },
                    ([], "*") if arg.names.is_empty() && arg.default_shown.is_some() => {
                        self.set(values, &arg.dest, RatArgValue::Default(arg.default_site));
                        return Ok(());
                    }
                    _ => {
                        for text in args {
                            row.push(self.convert((all, at), arg, text, arg.nargs != "...")?);
                        }
                    }
                }
                given.rows = vec![row];
            }
        }
        if matches!(arg.action.as_str(), "append" | "extend" | "append_const" | "count") {
            if let Some((_, RatArgValue::Given(old))) = values.iter().find(|(n, _)| *n == arg.dest) {
                given.sites = old.sites.iter().chain(&given.sites).copied().collect();
                given.rows = old.rows.iter().chain(&given.rows).cloned().collect();
            }
        }
        self.set(values, &arg.dest, RatArgValue::Given(given));
        Ok(())
    }

    #[allow(clippy::type_complexity)]
    fn parse(&mut self, all: &[RatArgParser], at: usize, args: &[String]) -> Result<(Vec<(String, RatArgValue)>, Vec<String>), RatArgStop> {
        let parser = &all[at];
        let error = |message: String| rat_args_error(parser, &message);
        let arg_error = |i: usize, message: String| error(format!("argument {}: {}", parser.args[i].shown_name().unwrap_or_default(), message));
        let mut values: Vec<(String, RatArgValue)> = Vec::new();
        for (i, arg) in parser.args.iter().enumerate() {
            let is_hidden = arg.dest == RAT_ARGS_HIDDEN || arg.default_shown.as_deref() == Some(RAT_ARGS_HIDDEN);
            if !is_hidden && !values.iter().any(|(n, _)| *n == arg.dest) {
                let value = if arg.default_text.is_some() { RatArgValue::Waiting(i) } else { RatArgValue::Default(arg.default_site) };
                values.push((arg.dest.clone(), value));
            }
        }
        for (name, site, text) in &parser.defaults {
            if !values.iter().any(|(n, _)| n == name) {
                let value = match text {
                    Some(text) => {
                        let plain = RatArg { convert: "str".to_string(), ..RatArg::default() };
                        let row = vec![self.convert((all, at), &plain, text, false)?];
                        RatArgValue::Given(RatArgGiven { site: *site, rows: vec![row], ..RatArgGiven::default() })
                    }
                    None => RatArgValue::Default(*site),
                };
                values.push((name.clone(), value));
            }
        }

        // `O` for an option, `A` for another argument and `-` for `--`.
        let mut pattern: Vec<u8> = Vec::new();
        let mut options: Vec<Option<Vec<RatArgOption>>> = Vec::new();
        for text in args {
            let is_after = pattern.contains(&b'-');
            let is_dashes = text == "--" && !is_after;
            let found = if is_dashes || is_after { None } else { parser.options_for(text) };
            pattern.push(if found.is_some() { b'O' } else if is_dashes { b'-' } else { b'A' });
            options.push(found);
        }

        let mut seen: Vec<usize> = Vec::new();
        let mut used: Vec<usize> = Vec::new();
        let mut extras: Vec<String> = Vec::new();
        let mut later: Vec<String> = Vec::new();
        let mut places: Vec<usize> = (0..parser.args.len()).filter(|i| parser.args[*i].names.is_empty()).collect();
        let conflicts = |i: usize, used: &[usize]| -> Option<usize> {
            let all = parser.either.iter().filter(|e| e.items.contains(&i)).flat_map(|e| e.items.iter().copied());
            all.filter(|o| *o != i).find(|o| used.contains(o))
        };
        macro_rules! take {
            ($i:expr, $args:expr, $option:expr) => {{
                let (i, args): (usize, &[String]) = ($i, $args);
                seen.push(i);
                // Python converts the values first.
                let is_used = !parser.args[i].names.is_empty() || !args.is_empty();
                if is_used {
                    used.push(i);
                    if let Some(other) = conflicts(i, &used) {
                        let arg = &parser.args[i];
                        for text in args {
                            self.convert((all, at), arg, text, true)?;
                        }
                        return Err(arg_error(i, format!("not allowed with argument {}", parser.args[other].shown_name().unwrap_or_default())));
                    }
                }
                self.take((all, at), &mut values, &mut later, (i, args, $option))?;
            }};
        }
        macro_rules! take_places {
            ($start:expr) => {{
                let mut start: usize = $start;
                let mut counts: Vec<usize> = Vec::new();
                for n in (1..=places.len()).rev() {
                    let wanted: Vec<_> = places[..n].iter().map(|i| parser.args[*i].pattern()).collect();
                    if let Some(found) = rat_args_match(&wanted, &pattern[start..]) {
                        counts = found;
                        let end = start + counts.iter().sum::<usize>();
                        if pattern.get(end) == Some(&b'O') {
                            while counts.last() == Some(&0) {
                                counts.pop();
                            }
                        }
                        break;
                    }
                }
                let taken: Vec<usize> = places.drain(..counts.len()).collect();
                for (i, count) in taken.into_iter().zip(counts) {
                    let mut own = args[start..start + count].to_vec();
                    let has_dashes = match parser.args[i].nargs.as_str() {
                        "A..." => pattern[start] == b'-',
                        "..." => false,
                        _ => pattern[start..start + count].contains(&b'-'),
                    };
                    if has_dashes {
                        if let Some(dashes) = own.iter().position(|a| a == "--") {
                            own.remove(dashes);
                        }
                    }
                    start += count;
                    take!(i, &own, "");
                }
                start
            }};
        }

        let last = options.iter().rposition(|o| o.is_some());
        let mut start = 0;
        while last.is_some_and(|l| start <= l) {
            let next = (start..args.len()).find(|i| options[*i].is_some()).unwrap_or(args.len());
            if start != next {
                let end = take_places!(start);
                if end > start {
                    start = end;
                    continue;
                }
            }
            if options[start].is_none() {
                extras.extend(args[start..next].iter().cloned());
                start = next;
            }
            let found = options[start].clone().unwrap_or_default();
            if found.len() > 1 {
                let names: Vec<&str> = found.iter().map(|f| f.1.as_str()).collect();
                return Err(error(format!("ambiguous option: {} could match {}", args[start], names.join(", "))));
            }
            let (mut i, mut name, mut sign, mut value) = found[0].clone();
            let mut taken: Vec<(usize, Vec<String>, String)> = Vec::new();
            let mut stop = start + 1;
            loop {
                let Some(own) = i else {
                    extras.push(args[start].clone());
                    break;
                };
                let arg = &parser.args[own];
                let count = |pattern: &[u8]| {
                    rat_args_match(&[arg.pattern()], pattern).map(|l| l[0]).ok_or_else(|| {
                        arg_error(own, match arg.nargs.as_str() {
                            "1" => "expected one argument".to_string(),
                            "?" => "expected at most one argument".to_string(),
                            "+" => "expected at least one argument".to_string(),
                            n => {
                                let n = arg.count_of(n);
                                format!("expected {} argument{}", n, if n == 1 { "" } else { "s" })
                            }
                        })
                    })
                };
                let Some(text) = value.take() else {
                    let n = count(&pattern[start + 1..])?;
                    stop = start + 1 + n;
                    taken.push((own, args[start + 1..stop].to_vec(), name));
                    break;
                };
                let n = count(b"A")?;
                if n == 0 && !name[1..].starts_with('-') && !text.is_empty() {
                    if sign.as_deref() == Some("=") || text.starts_with('-') {
                        return Err(arg_error(own, format!("ignored explicit argument {}", rat_repr_str(&text))));
                    }
                    taken.push((own, Vec::new(), name));
                    let first = text.chars().next().map_or(0, |c| c.len_utf8());
                    name = format!("-{}", &text[..first]);
                    i = parser.option(&name);
                    if i.is_none() {
                        extras.push(format!("-{}", text));
                        break;
                    }
                    let rest = &text[first..];
                    (sign, value) = match rest.strip_prefix('=') {
                        _ if rest.is_empty() => (None, None),
                        Some(rest) => (Some("=".to_string()), Some(rest.to_string())),
                        None => (Some(String::new()), Some(rest.to_string())),
                    };
                } else if n == 1 {
                    taken.push((own, vec![text], name));
                    break;
                } else {
                    return Err(arg_error(own, format!("ignored explicit argument {}", rat_repr_str(&text))));
                }
            }
            for (i, args, name) in taken {
                take!(i, &args, &name);
            }
            start = stop;
        }
        let stop = take_places!(start);
        extras.extend(args[stop..].iter().cloned());

        let mut missing: Vec<String> = Vec::new();
        for (i, arg) in parser.args.iter().enumerate().filter(|(i, _)| !seen.contains(i)) {
            if arg.required {
                missing.push(arg.shown_name().unwrap_or_default());
            } else if let (Some(text), true) = (
                &arg.default_text,
                values.iter().any(|(n, v)| *n == arg.dest && matches!(v, RatArgValue::Waiting(w) if *w == i)),
            ) {
                let row = vec![self.convert((all, at), arg, text, false)?];
                let given = RatArgGiven { site: arg.site, sites: vec![arg.site], rows: vec![row], ..RatArgGiven::default() };
                self.set(&mut values, &arg.dest, RatArgValue::Given(given));
            }
        }
        if !missing.is_empty() {
            return Err(error(format!("the following arguments are required: {}", missing.join(", "))));
        }
        for e in parser.either.iter().filter(|e| e.required) {
            if !e.items.iter().any(|i| used.contains(i)) {
                let names = e.items.iter().map(|i| &parser.args[*i]).filter(|a| a.is_shown()).filter_map(|a| a.shown_name());
                return Err(error(format!("one of the arguments {} is required", names.collect::<Vec<_>>().join(" "))));
            }
        }
        extras.extend(later);
        Ok((values, extras))
    }
}

/// Reads the arguments. The program converts the texts next, and `rat_args_finish` stops it.
fn rat_args_run(parser: i64, args: Option<Vec<String>>, allow_extras: bool) -> i64 {
    let args = args.unwrap_or_else(|| std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect());
    let all = rat_lock(&RAT_ARG_PARSERS).clone();
    let mut run = RatArgRun::default();
    match run.parse(&all, parser as usize, &args) {
        Ok((_, extras)) if !extras.is_empty() && !allow_extras => {
            run.stop = Some(rat_args_error(&all[parser as usize], &format!("unrecognized arguments: {}", extras.join(" "))));
        }
        Ok((values, extras)) => {
            run.values = values;
            run.extras = extras;
        }
        Err(stop) => run.stop = Some(stop),
    }
    let mut runs = rat_lock(&RAT_ARG_RUNS);
    let free = runs.iter().position(|r| r.is_none()).unwrap_or(runs.len());
    if free == runs.len() {
        runs.push(None);
    }
    runs[free] = Some(run);
    free as i64
}

fn rat_args_in<T>(run: i64, f: impl FnOnce(&mut RatArgRun) -> T) -> T {
    let mut runs = rat_lock(&RAT_ARG_RUNS);
    f(runs[run as usize].as_mut().expect("the arguments were read"))
}

/// The next text for a function of the program: its number, the text and if the choices matter.
fn rat_args_next(run: i64) -> (i64, String, bool) {
    rat_args_in(run, |r| {
        while let Some(t) = r.texts.get(r.next) {
            r.next += 1;
            if t.convert >= 0 {
                return (t.convert, t.text.clone(), t.has_choices);
            }
        }
        (-1, String::new(), false)
    })
}

/// Stops the program, since it can't convert the last text of `rat_args_next`.
fn rat_args_fail(run: i64, message: String) {
    let (parser, name) = rat_args_in(run, |r| {
        let t = &r.texts[r.next - 1];
        (t.parser, t.name.clone())
    });
    rat_args_done(run);
    rat_args_stop(parser as i64, format!("argument {}: {}", name, message));
}

fn rat_args_stop(parser: i64, message: String) {
    let stop = rat_args_with(parser, |p| rat_args_error(p, &message));
    rat_flush();
    eprint!("{}", stop.text);
    rat_sys_exit(2)
}

fn rat_args_exit(status: i64, message: Option<String>) {
    rat_flush();
    eprint!("{}", message.unwrap_or_default());
    rat_sys_exit(status)
}

/// Stops the program if the arguments are wrong or ask for help. Gives the help.
fn rat_args_finish(run: i64) -> Option<String> {
    let stop = rat_args_in(run, |r| r.stop.take())?;
    rat_args_done(run);
    if stop.is_error {
        rat_flush();
        eprint!("{}", stop.text);
        rat_sys_exit(2);
    }
    Some(stop.text)
}

fn rat_args_done(run: i64) {
    rat_lock(&RAT_ARG_RUNS)[run as usize] = None;
}

fn rat_args_extras(run: i64) -> Vec<String> {
    rat_args_in(run, |r| r.extras.clone())
}

fn rat_args_names(run: i64) -> Vec<String> {
    rat_args_in(run, |r| r.values.iter().map(|(n, _)| n.clone()).collect())
}

fn rat_args_given<T>(run: i64, name: &str, f: impl FnOnce(&RatArgRun, &RatArgGiven) -> T) -> T {
    let found = rat_args_in(run, |r| match r.values.iter().find(|(n, _)| n == name) {
        Some((_, RatArgValue::Given(g))) => Some(f(r, g)),
        _ => None,
    });
    found.unwrap_or_else(|| rat_raise("AttributeError", format!("'Namespace' object has no attribute '{}'", name)))
}

fn rat_args_is_given(run: i64, name: String, site: i64) -> bool {
    rat_args_in(run, |r| r.values.iter().any(|(n, v)| *n == name && matches!(v, RatArgValue::Given(g) if g.site == site)))
}

fn rat_args_is_default(run: i64, name: String, site: i64) -> bool {
    rat_args_in(run, |r| r.values.iter().any(|(n, v)| *n == name && matches!(v, RatArgValue::Default(s) if *s == site)))
}

fn rat_args_is_const(run: i64, name: String) -> bool {
    rat_args_given(run, &name, |_, g| g.is_const)
}

fn rat_args_flag(run: i64, name: String) -> bool {
    rat_args_given(run, &name, |_, g| g.flag)
}

fn rat_args_sites(run: i64, name: String) -> Vec<i64> {
    rat_args_given(run, &name, |_, g| g.sites.clone())
}

fn rat_args_text_rows(run: i64, name: String) -> Vec<Vec<String>> {
    rat_args_given(run, &name, |r, g| g.rows.iter().map(|row| row.iter().map(|t| r.texts[*t].text.clone()).collect()).collect())
}

fn rat_args_texts(run: i64, name: String) -> Vec<String> {
    rat_args_text_rows(run, name).concat()
}

fn rat_args_text(run: i64, name: String) -> String {
    rat_args_texts(run, name).pop().unwrap_or_default()
}

fn rat_args_made_rows(run: i64, name: String) -> Vec<Vec<i64>> {
    rat_args_given(run, &name, |r, g| g.rows.iter().map(|row| row.iter().map(|t| r.texts[*t].made).collect()).collect())
}

fn rat_args_mades(run: i64, name: String) -> Vec<i64> {
    rat_args_made_rows(run, name).concat()
}

fn rat_args_made(run: i64, name: String) -> i64 {
    rat_args_mades(run, name).pop().unwrap_or(0)
}

fn rat_args_help(parser: i64) -> String {
    rat_args_with(parser, |p| p.help())
}

fn rat_args_usage(parser: i64) -> String {
    rat_args_with(parser, |p| p.usage_line())
}

fn rat_args_print_error(text: String) {
    rat_flush();
    eprint!("{}", text);
}

fn rat_args_prog(parser: i64) -> String {
    rat_args_with(parser, |p| p.prog.clone())
}

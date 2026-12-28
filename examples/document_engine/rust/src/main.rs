//! The document engine in Rust, with the same steps as engine.rat.
//! Usage: engine INPUT CHUNKS_OUT SUMMARY_OUT THREADS
use serde_json::{json, Value};
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fmt::Write as _;
use std::fs::File;
use std::hash::{Hash, Hasher};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::time::Instant;

const LANGS: [&str; 4] = ["en", "de", "fr", "es"];
const BATCH: usize = 2000;
const CHUNK_WORDS: usize = 40;
const STEP: usize = 32;

#[derive(Default)]
struct Doc {
    problem: &'static str,
    key: u64,
    lang: String,
    words: u64,
    tokens: u64,
    keywords: Vec<String>,
    chunks: Vec<String>,
}

fn rejected(problem: &'static str) -> Doc {
    Doc { problem, ..Doc::default() }
}

fn token_count(words: &[&str]) -> u64 {
    words.iter().map(|w| (w.chars().count() as u64 + 3) / 4).sum()
}

fn ranked(counts: HashMap<&str, u64>, n: usize) -> Vec<(String, u64)> {
    let mut all: Vec<_> = counts.into_iter().collect();
    all.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    all.into_iter().take(n).map(|(w, c)| (w.to_string(), c)).collect()
}

/// Writes text as Python's `json.dumps` does, with `\u` for all but ASCII.
fn write_text(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            ' '..='~' => out.push(c),
            _ => {
                for unit in c.encode_utf16(&mut [0; 2]) {
                    let _ = write!(out, "\\u{:04x}", unit);
                }
            }
        }
    }
    out.push('"');
}

fn process(line: &str) -> Doc {
    let Ok(doc) = serde_json::from_str::<Value>(line) else { return rejected("bad json") };
    let Some(number) = doc["id"].as_i64().filter(|n| *n >= 1) else { return rejected("bad id") };
    if doc["title"].as_str().is_none_or(|t| t.trim().is_empty()) {
        return rejected("no title");
    }
    let Some(lang) = doc["lang"].as_str().filter(|l| LANGS.contains(l)) else { return rejected("unknown language") };
    let Some(text) = doc["text"].as_str().filter(|t| t.chars().count() >= 20) else { return rejected("too short") };
    let words: Vec<&str> = text.split_whitespace().collect();
    let lower = words.join(" ").to_lowercase();
    let mut chunks = Vec::new();
    let mut start = 0;
    while start == 0 || start + CHUNK_WORDS - STEP < words.len() {
        let part = &words[start..words.len().min(start + CHUNK_WORDS)];
        let mut chunk = String::new();
        let (n, tokens) = (chunks.len(), token_count(part));
        let _ = write!(chunk, "{{\"doc\": {number}, \"chunk\": {n}, \"lang\": \"{lang}\", \"tokens\": {tokens}, \"text\": ");
        write_text(&mut chunk, &part.join(" "));
        chunk.push('}');
        chunks.push(chunk);
        start += STEP;
    }
    let mut counts = HashMap::new();
    for w in lower.split_whitespace() {
        let w = w.trim_matches([' ', '.', ',', ';', ':', '!', '?']);
        if w.chars().count() > 4 {
            *counts.entry(w).or_insert(0) += 1;
        }
    }
    let mut hasher = DefaultHasher::new();
    lower.hash(&mut hasher);
    Doc {
        problem: "",
        key: hasher.finish(),
        lang: lang.to_string(),
        words: words.len() as u64,
        tokens: token_count(&words),
        keywords: ranked(counts, 3).into_iter().map(|(w, _)| w).collect(),
        chunks,
    }
}

fn process_batch(lines: Vec<String>) -> Vec<(Doc, u64)> {
    let timed = |line: &String| {
        let start = Instant::now();
        let doc = process(line);
        (doc, start.elapsed().as_nanos() as u64)
    };
    lines.iter().map(timed).collect()
}

#[derive(Default)]
struct Totals {
    read: u64,
    kept: u64,
    copies: u64,
    words: u64,
    tokens: u64,
    chunks: usize,
    problems: BTreeMap<&'static str, u64>,
    langs: BTreeMap<String, u64>,
    keywords: HashMap<String, u64>,
    seen: HashSet<u64>,
    times: Vec<u64>,
}

impl Totals {
    fn add(&mut self, batch: Vec<(Doc, u64)>, out: &mut impl Write) -> std::io::Result<()> {
        for (doc, time) in batch {
            self.times.push(time);
            self.read += 1;
            if !doc.problem.is_empty() {
                *self.problems.entry(doc.problem).or_default() += 1;
                continue;
            }
            if !self.seen.insert(doc.key) {
                self.copies += 1;
                continue;
            }
            self.kept += 1;
            self.words += doc.words;
            self.tokens += doc.tokens;
            self.chunks += doc.chunks.len();
            *self.langs.entry(doc.lang).or_default() += 1;
            for w in doc.keywords {
                *self.keywords.entry(w).or_default() += 1;
            }
            for chunk in doc.chunks {
                out.write_all(chunk.as_bytes())?;
                out.write_all(b"\n")?;
            }
        }
        Ok(())
    }

    fn summary(&self) -> String {
        let counts = self.keywords.iter().map(|(w, c)| (w.as_str(), *c)).collect();
        let top: BTreeMap<_, _> = ranked(counts, 10).into_iter().collect();
        let all = json!({"read": self.read, "kept": self.kept, "copies": self.copies, "words": self.words,
            "tokens": self.tokens, "chunks": self.chunks, "problems": self.problems, "languages": self.langs,
            "keywords": top});
        serde_json::to_string_pretty(&all).unwrap()
    }
}

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let [_, input, chunks_out, summary_out, threads] = &args[..] else {
        eprintln!("usage: engine INPUT CHUNKS_OUT SUMMARY_OUT THREADS");
        std::process::exit(1);
    };
    let threads: usize = threads.parse().expect("THREADS is a number");
    let begin = Instant::now();
    let mut totals = Totals::default();
    let mut out = BufWriter::new(File::create(chunks_out)?);
    let mut running = VecDeque::new();
    let mut lines = Vec::new();
    for line in BufReader::new(File::open(input)?).lines() {
        lines.push(line?);
        if lines.len() == BATCH {
            let batch = std::mem::take(&mut lines);
            if threads == 1 {
                totals.add(process_batch(batch), &mut out)?;
                continue;
            }
            running.push_back(std::thread::spawn(move || process_batch(batch)));
            if running.len() > threads {
                totals.add(running.pop_front().unwrap().join().unwrap(), &mut out)?;
            }
        }
    }
    for task in running {
        totals.add(task.join().unwrap(), &mut out)?;
    }
    totals.add(process_batch(lines), &mut out)?;
    out.flush()?;
    std::fs::write(summary_out, totals.summary() + "\n")?;
    let took = begin.elapsed().as_secs_f64();
    totals.times.sort_unstable();
    let at = |p: usize| totals.times[totals.times.len() * p / 100] as f64 / 1000.0;
    println!("{}", json!({"seconds": took, "p50_us": at(50), "p95_us": at(95), "p99_us": at(99)}));
    Ok(())
}

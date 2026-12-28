//! The same steps as agents.rat. Usage: agents AGENTS THREADS
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Instant;

const TOOLS: [&str; 4] = ["search", "calculate", "remember", "recall"];

#[derive(Default)]
struct Outcome {
    done: i64,
    retries: i64,
    check: i64,
}

fn next_seed(seed: i64) -> i64 {
    (seed * 1103515245 + 12345) % 2147483648
}

fn calculate(text: &str) -> i64 {
    let mut stack: Vec<i64> = Vec::new();
    for part in text.split_whitespace() {
        if let "+" | "*" | "-" = part {
            let (b, a) = (stack.pop().unwrap(), stack.pop().unwrap());
            stack.push(match part {
                "+" => a + b,
                "*" => a * b,
                _ => a - b,
            });
        } else {
            stack.push(part.parse().unwrap());
        }
    }
    stack[0]
}

/// `None` is a failed call.
fn call_tool(name: &str, argument: &str, memory: &mut HashMap<String, i64>, attempt: i64) -> Option<i64> {
    match name {
        "search" if attempt == 0 && argument.len() % 3 == 0 => None,
        "search" => Some(argument.chars().map(|c| c as i64).sum::<i64>() % 1000),
        "calculate" => Some(calculate(argument)),
        "remember" => {
            let (key, value) = argument.split_once('=').unwrap();
            memory.insert(key.to_string(), value.parse().unwrap());
            Some(memory.len() as i64)
        }
        _ => memory.get(argument).copied(),
    }
}

fn run_agent(number: i64) -> Outcome {
    let mut memory = HashMap::new();
    let mut seed = next_seed(number);
    let mut total = Outcome::default();
    for step in 0..20 {
        seed = next_seed(seed);
        let tool = TOOLS[(seed / 1024 % 4) as usize];
        let n = seed / 4096 % 50;
        let argument = match tool {
            "calculate" => format!("{n} {step} + {} *", n % 7),
            "remember" => format!("k{}={n}", n % 5),
            "recall" => format!("k{}", n % 5),
            _ => "topic ".to_string() + &"x".repeat((n % 9) as usize),
        };
        let message = json!({"tool": tool, "argument": argument}).to_string();
        let call: Value = serde_json::from_str(&message).unwrap();
        for attempt in 0..2 {
            let (name, argument) = (call["tool"].as_str().unwrap(), call["argument"].as_str().unwrap());
            if let Some(result) = call_tool(name, argument, &mut memory, attempt) {
                total.check = (total.check * 31 + result) % 1000000007;
                total.done += 1;
                break;
            }
            total.retries += 1;
        }
    }
    total
}

fn add(mut total: Outcome, one: Outcome) -> Outcome {
    total.done += one.done;
    total.retries += one.retries;
    total.check = (total.check + one.check) % 1000000007;
    total
}

fn main() {
    let args: Vec<i64> = std::env::args().skip(1).map(|a| a.parse().expect("a number")).collect();
    let [agents, threads] = args[..] else { panic!("usage: agents AGENTS THREADS") };
    let begin = Instant::now();
    let part = |i: i64| (agents * i / threads)..(agents * (i + 1) / threads);
    let tasks: Vec<_> = (0..threads).map(part).map(|p| std::thread::spawn(|| p.map(run_agent).fold(Outcome::default(), add))).collect();
    let total = tasks.into_iter().map(|t| t.join().unwrap()).fold(Outcome::default(), add);
    println!("agents {agents} done {} retries {}", total.done, total.retries);
    println!("check {}", total.check);
    eprintln!("{}", begin.elapsed().as_secs_f64());
}

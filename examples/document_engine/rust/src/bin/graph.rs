//! The same steps as graph.rat. Usage: graph NODES
use std::collections::VecDeque;
use std::time::Instant;

fn make_graph(nodes: usize, degree: usize) -> Vec<Vec<usize>> {
    let mut graph = vec![Vec::new(); nodes];
    let mut seed: usize = 12345;
    for (a, links) in graph.iter_mut().enumerate() {
        for _ in 0..degree {
            seed = (seed * 1103515245 + 12345) % 2147483648;
            let b = if seed % 100 < 98 { a / 1000 * 1000 + seed / 128 % 1000 } else { seed / 128 % nodes };
            if b < nodes {
                links.push(b);
            }
        }
    }
    graph
}

fn distances(graph: &[Vec<usize>], start: usize) -> Vec<i64> {
    let mut dist = vec![-1; graph.len()];
    dist[start] = 0;
    let mut queue = VecDeque::from([start]);
    while let Some(a) = queue.pop_front() {
        for &b in &graph[a] {
            if dist[b] < 0 {
                dist[b] = dist[a] + 1;
                queue.push_back(b);
            }
        }
    }
    dist
}

fn root(parent: &mut [usize], mut x: usize) -> usize {
    while parent[x] != x {
        parent[x] = parent[parent[x]];
        x = parent[x];
    }
    x
}

fn groups(graph: &[Vec<usize>]) -> usize {
    let mut parent: Vec<usize> = (0..graph.len()).collect();
    let mut count = graph.len();
    for (a, links) in graph.iter().enumerate() {
        for &b in links {
            let (ra, rb) = (root(&mut parent, a), root(&mut parent, b));
            if ra != rb {
                parent[ra] = rb;
                count -= 1;
            }
        }
    }
    count
}

fn page_rank(graph: &[Vec<usize>], rounds: usize) -> Vec<f64> {
    let n = graph.len() as f64;
    let mut rank = vec![1.0 / n; graph.len()];
    for _ in 0..rounds {
        let mut new = vec![0.15 / n; graph.len()];
        for (a, links) in graph.iter().enumerate() {
            let share = 0.85 * rank[a] / links.len() as f64;
            for &b in links {
                new[b] += share;
            }
        }
        rank = new;
    }
    rank
}

fn main() {
    let nodes: usize = std::env::args().nth(1).and_then(|n| n.parse().ok()).expect("usage: graph NODES");
    let begin = Instant::now();
    let graph = make_graph(nodes, 5);
    println!("links {}", graph.iter().map(Vec::len).sum::<usize>());
    for start in [0, nodes / 2, nodes - 1] {
        let dist = distances(&graph, start);
        let reached = dist.iter().filter(|d| **d >= 0).count();
        let (farthest, sum) = (dist.iter().max().unwrap(), dist.iter().sum::<i64>());
        println!("from {start} reached {reached} farthest {farthest} sum {sum}");
    }
    println!("groups {}", groups(&graph));
    let rank = page_rank(&graph, 10);
    let mut best: Vec<usize> = (0..nodes).collect();
    best.sort_by(|a, b| rank[*b].total_cmp(&rank[*a]).then(a.cmp(b)));
    let top: Vec<_> = best[..5].iter().map(|i| (*i, (rank[*i] * nodes as f64 * 1e6).round() / 1e6)).collect();
    println!("top {top:?}");
    eprintln!("{}", begin.elapsed().as_secs_f64());
}

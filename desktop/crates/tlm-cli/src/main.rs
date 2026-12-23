use std::io::{self, BufRead, Write};
use std::time::Instant;
use tlm_core::Engine;

fn usage() {
    eprintln!(
        "tlm {}\n\nusage:\n  tlm convert <text>            convert text\n  tlm suggest <word>            list candidates\n  tlm eval <file.tsv>           roman<TAB>expected, prints top-1 / top-5\n  tlm dump <file>               one roman word per line, prints the top 5 candidates (tab separated)\n  tlm fix|formal|summary        writing tools on Devanagari text from the arguments or stdin\n  tlm preeti-to-unicode [text]  convert Preeti text to Unicode (arguments or stdin)\n  tlm unicode-to-preeti [text]  convert Unicode text to Preeti (arguments or stdin)\n  echo text | tlm               convert stdin line by line",
        env!("CARGO_PKG_VERSION")
    );
}

/// Runs `f` over `items` on every core and returns the results in order.
fn par_map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(items.len().max(1));
    let chunk = items.len().div_ceil(threads).max(1);
    let f = &f;
    std::thread::scope(|s| {
        let hs: Vec<_> = items.chunks(chunk).map(|c| s.spawn(move || c.iter().map(f).collect::<Vec<R>>())).collect();
        hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
    })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(cmd @ ("preeti-to-unicode" | "unicode-to-preeti")) = args.first().map(String::as_str) {
        let text = if args.len() > 1 {
            args[1..].join(" ")
        } else {
            io::read_to_string(io::stdin()).unwrap_or_default()
        };
        let out = if cmd == "preeti-to-unicode" {
            tlm_core::preeti_to_unicode(&text)
        } else {
            tlm_core::unicode_to_preeti(&text)
        };
        print!("{out}");
        if args.len() > 1 {
            println!();
        }
        return;
    }
    if let Some(tool @ ("fix" | "formal" | "summary")) = args.first().map(String::as_str) {
        let text = if args.len() > 1 { args[1..].join(" ") } else { io::read_to_string(io::stdin()).unwrap_or_default() };
        let t = Instant::now();
        let tools = tlm_core::TextTools::bundled();
        let load = t.elapsed();
        print!("{}", tools.run(tool, &text).unwrap_or_default());
        if args.len() > 1 { println!(); }
        if std::env::var_os("TLM_TIMING").is_some() { eprintln!("load {load:?}, total {:?}", t.elapsed()); }
        return;
    }
    let t0 = Instant::now();
    let engine = Engine::bundled();
    let load = t0.elapsed();
    match args.first().map(String::as_str) {
        Some("convert") => println!("{}", engine.convert_text(&args[1..].join(" "))),
        Some("suggest") => {
            for (i, c) in engine.suggest(args.get(1).map(String::as_str).unwrap_or(""), 8).iter().enumerate() {
                println!("{}  {}", i + 1, c);
            }
        }
        Some("eval") => {
            let Some(path) = args.get(1) else { return usage() };
            let data = std::fs::read_to_string(path).expect("cannot read file");
            let rows: Vec<(&str, &str)> = data.lines().filter_map(|l| {
                let mut p = l.split('\t');
                Some((p.next()?, p.next()?))
            }).collect();
            let t = Instant::now();
            let res = par_map(&rows, |&(r, e)| {
                let c = engine.suggest(r, 5);
                (c.first().map(String::as_str) == Some(e), c.iter().any(|x| x == e))
            });
            let n = rows.len().max(1) as f64;
            let t1 = res.iter().filter(|r| r.0).count() as f64;
            let t5 = res.iter().filter(|r| r.1).count() as f64;
            println!("{} words  top-1 {:.2}%  top-5 {:.2}%  {:.1} ms/word (all cores)  load {:?}", rows.len(), 100.0 * t1 / n, 100.0 * t5 / n, t.elapsed().as_secs_f64() * 1000.0 / n, load);
        }
        Some("dump") => {
            let Some(path) = args.get(1) else { return usage() };
            let data = std::fs::read_to_string(path).expect("cannot read file");
            let words: Vec<&str> = data.lines().collect();
            let res = par_map(&words, |w| engine.suggest(w, 5));
            let mut out = io::stdout().lock();
            for (w, c) in words.iter().zip(res) {
                let _ = writeln!(out, "{}\t{}", w, c.join("\t"));
            }
        }
        Some("-h") | Some("--help") => usage(),
        None => {
            let stdin = io::stdin();
            let mut out = io::stdout().lock();
            for line in stdin.lock().lines().map_while(Result::ok) {
                let _ = writeln!(out, "{}", engine.convert_text(&line));
            }
        }
        _ => usage(),
    }
}

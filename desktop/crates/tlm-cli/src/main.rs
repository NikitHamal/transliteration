use std::io::{self, BufRead, Write};
use std::time::Instant;
use tlm_core::Engine;

fn usage() {
    eprintln!(
        "tlm {}\n\nusage:\n  tlm convert <text>            convert text\n  tlm suggest <word>            list candidates\n  tlm eval <file.tsv>           roman<TAB>expected, prints top-1 / top-5\n  tlm dump <file>               one roman word per line, prints the top 5 candidates (tab separated)\n  tlm fix|formal|summary        writing tools on Devanagari text from the arguments or stdin\n  tlm byakaran [opts]           Byakaran v0.1 Nepali grammar & spelling runtime (.byk4)\n  tlm pack <data-dir>           pre-compile lex_ne.tlxb + subword_lm.clm1 for fast cold start\n  tlm bench [opts]              benchmark cold start, ms/word, homograph suite, and Byakaran\n  tlm preeti-to-unicode [text]  convert Preeti text to Unicode (arguments or stdin)\n  tlm unicode-to-preeti [text]  convert Unicode text to Preeti (arguments or stdin)\n  echo text | tlm               convert stdin line by line",
        env!("CARGO_PKG_VERSION")
    );
}

fn byakaran_usage() {
    eprintln!(
        "tlm byakaran (Byakaran {})\n\nusage:\n  tlm byakaran [OPTIONS] [TEXT...]\n\noptions:\n  --model <path>             Path to .byk4 model (or BYAKARAN_MODEL_PATH)\n  --tokenizer <path>         Path to Consica-v11 tokenizer.json (or BYAKARAN_TOKENIZER_PATH)\n  --preset <name>            Gate preset (balanced, max_recall, high_prec_95, ultra_safe_97; legacy: high_prec_90, strict_95, max_safe_98)\n  --sent-threshold <f32>     Override sentence error probability gate threshold\n  --span-margin <f32>        Override per-token span tagger log-probability margin\n  --max-passes <1|2>         Number of refinement passes (default: 1)\n  --no-guard                 Disable zero-FP byakaran_guard() post-processor\n  --no-diff-verify           Disable word-level diff verification & protected-span guard\n  --min-span-err-prob <f32>  Revert edited spans whose max source token error prob is below threshold\n  --min-edit-margin <f32>    Revert edited spans whose mean decoded top1-top2 margin is below threshold\n  --max-span-copy-prob <f32> Revert edited spans whose mean decoded copy-gate prob exceeds threshold\n  --json                     Emit JSON result per line (includes diff_report)\n  --bench                    Print timing and throughput benchmark summary to stderr\n  -h, --help                 Show this help message\n\nReads positional text arguments or stdin line by line.",
        tlm_byakaran::BYAKARAN_VERSION
    );
}

fn run_byakaran(args: &[String]) {
    let mut model_path: Option<String> = std::env::var("BYAKARAN_MODEL_PATH").ok();
    let mut tokenizer_path: Option<String> = std::env::var("BYAKARAN_TOKENIZER_PATH").ok();
    let mut preset: Option<String> = None;
    let mut sent_threshold: Option<f32> = None;
    let mut span_margin: Option<f32> = None;
    let mut max_passes: usize = 1;
    let mut apply_guard = true;
    let mut verify_word_diffs = true;
    let mut min_span_err_prob: Option<f32> = None;
    let mut min_edit_margin: Option<f32> = None;
    let mut max_span_copy_prob: Option<f32> = None;
    let mut json_out = false;
    let mut bench = false;
    let mut text_parts: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                byakaran_usage();
                return;
            }
            "--model" => {
                i += 1;
                model_path = args.get(i).cloned();
            }
            "--tokenizer" => {
                i += 1;
                tokenizer_path = args.get(i).cloned();
            }
            "--preset" => {
                i += 1;
                preset = args.get(i).cloned();
            }
            "--sent-threshold" => {
                i += 1;
                sent_threshold = args.get(i).and_then(|s| s.parse::<f32>().ok());
            }
            "--span-margin" => {
                i += 1;
                span_margin = args.get(i).and_then(|s| s.parse::<f32>().ok());
            }
            "--max-passes" => {
                i += 1;
                max_passes = args
                    .get(i)
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(1)
                    .clamp(1, 2);
            }
            "--no-guard" => apply_guard = false,
            "--no-diff-verify" => verify_word_diffs = false,
            "--min-span-err-prob" => {
                i += 1;
                min_span_err_prob = args.get(i).and_then(|s| s.parse::<f32>().ok());
            }
            "--min-edit-margin" => {
                i += 1;
                min_edit_margin = args.get(i).and_then(|s| s.parse::<f32>().ok());
            }
            "--max-span-copy-prob" => {
                i += 1;
                max_span_copy_prob = args.get(i).and_then(|s| s.parse::<f32>().ok());
            }
            "--json" => json_out = true,
            "--bench" => bench = true,
            other => text_parts.push(other.to_string()),
        }
        i += 1;
    }

    let Some(mpath) = model_path else {
        eprintln!("error: --model <path> or BYAKARAN_MODEL_PATH is required");
        byakaran_usage();
        std::process::exit(1);
    };
    let Some(tpath) = tokenizer_path else {
        eprintln!("error: --tokenizer <path> or BYAKARAN_TOKENIZER_PATH is required");
        byakaran_usage();
        std::process::exit(1);
    };

    let t_load = Instant::now();
    let model_bytes = std::fs::read(&mpath).unwrap_or_else(|e| {
        eprintln!("error reading model '{mpath}': {e}");
        std::process::exit(1);
    });
    let model = tlm_byakaran::ByakaranModel::from_bytes(model_bytes).unwrap_or_else(|e| {
        eprintln!("error parsing .byk4 model '{mpath}': {e}");
        std::process::exit(1);
    });
    let tok_json = std::fs::read_to_string(&tpath).unwrap_or_else(|e| {
        eprintln!("error reading tokenizer '{tpath}': {e}");
        std::process::exit(1);
    });
    let tokenizer = tlm_byakaran::BpeTokenizer::from_json_str(&tok_json).unwrap_or_else(|e| {
        eprintln!("error parsing tokenizer '{tpath}': {e}");
        std::process::exit(1);
    });
    let load_elapsed = t_load.elapsed();

    let opts = tlm_byakaran::CorrectionOptions {
        preset,
        sent_threshold,
        span_margin,
        max_passes,
        apply_guard,
        verify_word_diffs,
        min_span_err_prob,
        min_edit_margin,
        max_span_copy_prob,
        ..Default::default()
    };

    let lines: Vec<String> = if !text_parts.is_empty() {
        vec![text_parts.join(" ")]
    } else {
        io::stdin()
            .lock()
            .lines()
            .map_while(Result::ok)
            .filter(|l| !l.trim().is_empty())
            .collect()
    };

    let t_run = Instant::now();
    let mut out = io::stdout().lock();
    let mut total_out_tokens = 0usize;
    let mut early_exits = 0usize;

    for line in &lines {
        let res = model.correct_text(&tokenizer, line, &opts).unwrap_or_else(|e| {
            eprintln!("error: {e}");
            std::process::exit(1);
        });
        total_out_tokens += res.out_ids.len();
        if res.early_exit {
            early_exits += 1;
        }
        if json_out {
            let _ = writeln!(out, "{}", serde_json::to_string(&res).unwrap_or_default());
        } else {
            let _ = writeln!(out, "{}", res.text);
        }
    }

    if bench {
        let run_secs = t_run.elapsed().as_secs_f64();
        let n = lines.len().max(1) as f64;
        let ms_per_sent = (run_secs * 1000.0) / n;
        let tok_per_sec = if run_secs > 0.0 { (total_out_tokens as f64) / run_secs } else { 0.0 };
        eprintln!(
            "byakaran {} bench: load={:.1}ms sentences={} early_exit={} total={:.1}ms avg={:.1}ms/sent out_tok/s={:.1}",
            tlm_byakaran::BYAKARAN_VERSION,
            load_elapsed.as_secs_f64() * 1000.0,
            lines.len(),
            early_exits,
            run_secs * 1000.0,
            ms_per_sent,
            tok_per_sec
        );
    }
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


fn run_pack(args: &[String]) {
    let dir = args
        .first()
        .cloned()
        .or_else(|| std::env::var("TLM_DATA").ok())
        .unwrap_or_else(|| "data".to_string());
    let p = std::path::Path::new(&dir);
    let t0 = Instant::now();
    match Engine::pack_dir(p) {
        Ok((tlxb, clm1)) => {
            println!(
                "Packed {} in {:.1}ms: lex_ne.tlxb ({:.2} MB), subword_lm.clm1 ({:.2} MB)",
                p.display(),
                t0.elapsed().as_secs_f64() * 1000.0,
                tlxb as f64 / 1_048_576.0,
                clm1 as f64 / 1_048_576.0
            );
        }
        Err(e) => {
            eprintln!("error packing '{}': {e}", p.display());
            std::process::exit(1);
        }
    }
}

fn run_bench(args: &[String]) {
    let mut data_dir: Option<String> = std::env::var("TLM_DATA").ok();
    let mut iters: usize = 100;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--data" => {
                i += 1;
                data_dir = args.get(i).cloned();
            }
            "--iters" => {
                i += 1;
                iters = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(100).max(1);
            }
            other if !other.starts_with('-') && data_dir.is_none() => {
                data_dir = Some(other.to_string());
            }
            _ => {}
        }
        i += 1;
    }

    let t_load = Instant::now();
    let engine = if let Some(ref d) = data_dir {
        Engine::load_dir(std::path::Path::new(d)).unwrap_or_else(|e| {
            eprintln!("error loading '{d}': {e}");
            std::process::exit(1);
        })
    } else {
        Engine::bundled()
    };
    let load_ms = t_load.elapsed().as_secs_f64() * 1000.0;

    let words: &[&str] = &[
        "namaste", "nepal", "kathmandu", "bholi", "airport", "jana", "parxa", "chiso", "pani",
        "khana", "man", "lagyo", "ghar", "kam", "xa", "malai", "timi", "kata", "lageko", "hami",
        "pokhara", "uniharu", "aaye", "paisa", "vayo", "usle", "kitab", "padhna", "bidyarthi",
        "tapai", "ramro", "sathi", "kura", "garna", "din", "raat", "samaya", "desh", "bhasa",
        "sarkar", "bikas", "shiksha", "swasthya", "jindagi", "maya", "khusi", "dukha", "aaja",
        "hijo", "parsi", "bihana", "beluka", "kati", "kina", "kasari", "kahile", "sabai", "dherai",
        "thorai", "thulo",
    ];

    // 1. Uncached cold-word pass (every word seen once, zero cache hits)
    let mut cold_us: Vec<f64> = Vec::with_capacity(words.len());
    let t_cold = Instant::now();
    for &w in words {
        let tw = Instant::now();
        let _ = engine.suggest(w, 5);
        cold_us.push(tw.elapsed().as_secs_f64() * 1_000_000.0);
    }
    let cold_total_ms = t_cold.elapsed().as_secs_f64() * 1000.0;
    cold_us.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let cn = cold_us.len();
    let cold_mean_ms = cold_total_ms / (cn as f64);
    let cold_p50_ms = cold_us[cn / 2] / 1000.0;
    let cold_p95_ms = cold_us[(cn * 95) / 100] / 1000.0;
    let cold_p99_ms = cold_us[(cn * 99) / 100] / 1000.0;

    // 2. Warm cached pass
    let mut per_word_us: Vec<f64> = Vec::with_capacity(words.len() * iters);
    let t_all = Instant::now();
    for _ in 0..iters {
        for &w in words {
            let tw = Instant::now();
            let _ = engine.suggest(w, 5);
            per_word_us.push(tw.elapsed().as_secs_f64() * 1_000_000.0);
        }
    }
    let total_ms = t_all.elapsed().as_secs_f64() * 1000.0;
    per_word_us.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = per_word_us.len();
    let mean_ms = total_ms / (n as f64);
    let p50_ms = per_word_us[n / 2] / 1000.0;

    let homographs: &[(&str, &str)] = &[
        ("bholi airport jana parxa", "जान"),
        ("chiso pani khana man lagyo", "चिसो पानी"),
        ("ghar ma kam xa", "काम"),
        ("paisa kam vayo", "पैसा कम"),
        ("malai pani jana man xa", "पनि जान"),
        ("tato pani dinu na", "तातो पानी"),
        ("ek glass pani dinus", "ग्लास पानी"),
        ("uniharu ghar aaye", "आए"),
        ("ma ghar aaye", "आएँ"),
        ("timi kata jana lageko", "कता जान"),
        ("ramro katha sunau", "कथा"),
        ("kti ko nam k ho", "केटी"),
        ("5 jana manxe aaye", "जना"),
        ("yo kta ho", "केटा"),
    ];
    let mut h_pass = 0usize;
    for &(inp, expect_sub) in homographs {
        let out = engine.convert_text(inp);
        if out.contains(expect_sub) {
            h_pass += 1;
        } else {
            eprintln!("  [MISS] {inp:?} -> {out:?} (expected substring {expect_sub:?})");
        }
    }

    let t_sent = Instant::now();
    let sent_iters = iters.min(50);
    let mut sent_words = 0usize;
    for _ in 0..sent_iters {
        for &(inp, _) in homographs {
            let _ = engine.convert_text(inp);
            sent_words += inp.split_whitespace().count();
        }
    }
    let sent_total_ms = t_sent.elapsed().as_secs_f64() * 1000.0;
    let sent_ms_per_word = sent_total_ms / (sent_words.max(1) as f64);

    println!("=== tlm-core benchmark ===");
    println!("  cold_load_ms     : {load_ms:.2} ms ({} words)", engine.word_count());
    println!(
        "  uncached_suggest : mean={cold_mean_ms:.4} ms/word | p50={cold_p50_ms:.4} ms | p95={cold_p95_ms:.4} ms | p99={cold_p99_ms:.4} ms ({cn} unique words)"
    );
    println!(
        "  cached_suggest   : mean={mean_ms:.4} ms/word | p50={p50_ms:.4} ms ({n} lookups, {:.0} words/sec)",
        (n as f64) / (total_ms / 1000.0)
    );
    println!(
        "  convert_text     : {sent_ms_per_word:.4} ms/word with contextual reranker + padayog ({sent_words} words)"
    );
    println!("  homographs       : {h_pass}/{} passed", homographs.len());
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("byakaran") {
        run_byakaran(&args[1..]);
        return;
    }
    if args.first().map(String::as_str) == Some("pack") {
        run_pack(&args[1..]);
        return;
    }
    if args.first().map(String::as_str) == Some("bench") {
        run_bench(&args[1..]);
        return;
    }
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

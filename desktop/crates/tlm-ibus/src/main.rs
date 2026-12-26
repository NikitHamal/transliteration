//! Native Linux IBus engine for TransliterationLM (pure Wayland & X11).

mod config;
#[cfg(target_os = "linux")]
mod dbus;
mod engine;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "tlm-ibus {}\nNative Linux IBus engine for Romanized Nepali (Wayland & X11).\n\n  --ibus       run as an IBus component launched by ibus-daemon\n  --version    print version\n  --help       show this help\n\nConfig: {}",
            env!("CARGO_PKG_VERSION"),
            tlm_common::config::config_path().display()
        );
        return;
    }
    if args.iter().any(|a| a == "--version") {
        println!("tlm-ibus {}", env!("CARGO_PKG_VERSION"));
        return;
    }

    #[cfg(target_os = "linux")]
    {
        if let Err(err) = dbus::run_ibus_daemon() {
            eprintln!("tlm-ibus: {err}");
            std::process::exit(1);
        }
    }

    #[cfg(not(target_os = "linux"))]
    {
        eprintln!("tlm-ibus is only supported on Linux IBus sessions.");
        std::process::exit(1);
    }
}

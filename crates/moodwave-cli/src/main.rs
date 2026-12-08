//! `moodwave` CLI — scan, export, and PSP-engine analysis entry point.
//!
//! Live subcommands: `psp-analyze`, `scan`, `export`.

use std::path::{Path, PathBuf};

use anyhow::Result;
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "moodwave", version, about = "Moodwave music intelligence core")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Analyze an audio file with the frozen PSP SensMe Channels engine
    PspAnalyze {
        path: String,
        /// Print per-slot pair scores
        #[arg(long)]
        pairs: bool,
    },
    /// Scan a directory into the local library
    Scan {
        path: String,
        /// Library database file
        #[arg(long, default_value = "~/.moodwave/library.db")]
        db: String,
    },
    /// Export the library (tracks, analyses, classifications) as JSON
    Export {
        /// Library database file
        #[arg(long, default_value = "~/.moodwave/library.db")]
        db: String,
        /// Output file (default: stdout)
        #[arg(short, long)]
        out: Option<String>,
    },
}

/// Expand a leading `~` to the user's home directory.
fn expand_tilde(path: &str) -> std::path::PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return Path::new(&home).join(rest);
        }
    }
    PathBuf::from(path)
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::PspAnalyze { path, pairs } => {
            let pcm = moodwave_audio::load_pcm(&path)?;
            let out = moodwave_psp_orig::analyze_pcm(&pcm)?;
            println!("algorithm: {}", moodwave_psp_orig::PSP_ENGINE_VERSION);
            println!(
                "fed={} chunks={} runs={} mask={:#06x} window_start_ms={} (window {})",
                out.fed_chunks,
                out.chunks,
                out.runs,
                out.mask,
                out.window_start_ms,
                moodwave_psp_orig::ANALYSIS_WINDOW_VERSION
            );
            // Map the DB-column-bit mask onto the core channel set.
            let scores = moodwave_psp_orig::channel_scores(out.mask);
            let names: Vec<&str> = scores
                .iter()
                .enumerate()
                .filter(|(_, s)| **s >= 0.5)
                .map(|(i, _)| moodwave_core::models::Channel::ALL[i].id())
                .collect();
            if names.is_empty() {
                println!("channels: (none)");
            } else {
                println!("channels: {}", names.join(", "));
            }
            if out.fallback_applied {
                println!("note: gate-block fallback applied (non-native heuristic)");
            }
            println!("kind2: {:?}", out.kind2);
            println!("kind3: {:?}", out.kind3);
            if pairs {
                for (i, p) in out.pairs.iter().enumerate() {
                    println!("  slot {i:2}: {p}");
                }
            }
        }
        Command::Scan { path, db } => {
            let db_path = expand_tilde(&db);
            if let Some(parent) = db_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut lib = moodwave_core::Library::open(&db_path)?;
            let stats = moodwave_core::scan::scan_directory(&mut lib, Path::new(&path))?;
            println!(
                "scan complete: {} added, {} updated, {} unchanged, {} skipped",
                stats.added, stats.updated, stats.unchanged, stats.skipped
            );
        }
        Command::Export { db, out } => {
            let db_path = expand_tilde(&db);
            let lib = moodwave_core::Library::open(&db_path)?;
            let entries: Vec<serde_json::Value> = lib
                .all_tracks()?
                .into_iter()
                .map(|t| {
                    serde_json::json!({
                        "track": t,
                        "analysis": lib.analysis_for(t.id).ok(),
                        "classification": lib.classification_for(t.id).ok(),
                    })
                })
                .collect();
            let doc = serde_json::json!({ "library_version": 1, "tracks": entries });
            let text = serde_json::to_string_pretty(&doc)?;
            match out {
                Some(p) => {
                    std::fs::write(p, text)?;
                }
                None => println!("{text}"),
            }
        }
    }
    Ok(())
}

//! `aurion-studio [dossier]`. Without a folder (double click), asks for one.

mod folder;

use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use aurion_studio::night::{self, Options, Summary, OUTPUT};

const HELP: &str = "Aurion Studio : réduit le bruit des photos RAW (DNG) d'une nuit Aurion.

  aurion-studio [options] [dossier de la nuit]

Sans dossier, une fenêtre permet de le choisir. Les originaux ne sont jamais modifiés : les
résultats (DNG et JPEG) vont dans un sous-dossier « studio ».

  --force N      réduction du bruit, de 0 (aucune) à 100 (maximale). 85 par défaut
  --voisines N   photos comparées avant et après chaque photo, de 0 à 20. 5 par défaut
  --version, --aide";

struct Args {
    folder: Option<PathBuf>,
    options: Options,
}

fn parse(args: impl Iterator<Item = std::ffi::OsString>) -> Result<Option<Args>, String> {
    let mut a = Args { folder: None, options: Options::default() };
    let mut args = args;
    while let Some(arg) = args.next() {
        let text = arg.to_string_lossy().into_owned();
        let mut number = |max: usize| {
            let v = args.next().and_then(|v| v.to_str().and_then(|v| v.parse::<usize>().ok()));
            v.filter(|&v| v <= max).ok_or(format!("{} : nombre attendu, de 0 à {}", text, max))
        };
        match text.as_str() {
            "--aide" | "--help" | "-h" => {
                println!("{}", HELP);
                return Ok(None);
            }
            "--version" | "-V" => {
                println!("Aurion Studio {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            "--force" => a.options.strength = number(100)? as f32 / 100.0,
            "--voisines" => a.options.neighbours = number(20)?,
            t if t.starts_with("--") => return Err(format!("option inconnue : {}", t)),
            _ if a.folder.is_some() => return Err("un seul dossier à la fois".into()),
            _ => a.folder = Some(PathBuf::from(arg)),
        }
    }
    Ok(Some(a))
}

fn main() -> ExitCode {
    let args = match parse(std::env::args_os().skip(1)) {
        Ok(Some(a)) => a,
        Ok(None) => return ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{}\n\n{}", e, HELP);
            return ExitCode::from(2);
        }
    };
    println!("Aurion Studio {}\n", env!("CARGO_PKG_VERSION"));
    let result = match args.folder.or_else(folder::ask) {
        Some(f) => run(&f, &args.options),
        None => Err("Aucun dossier choisi.".into()),
    };
    let ok = match &result {
        Ok(ok) => *ok,
        Err(e) => {
            eprintln!("{}", e);
            false
        }
    };
    // Started by a double click: the window would close before being read
    if cfg!(windows) && std::io::stdin().is_terminal() {
        print!("\nAppuyez sur Entrée pour fermer.");
        let _ = std::io::stdout().flush();
        let _ = std::io::stdin().read_line(&mut String::new());
    }
    if ok { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

fn run(root: &Path, options: &Options) -> Result<bool, String> {
    let nights = night::find(root).map_err(|e| format!("Dossier illisible : {} ({})", root.display(), e))?;
    let total: usize = nights.values().map(Vec::len).sum();
    if total == 0 {
        return Err(format!("Aucune photo DNG dans {}", root.display()));
    }
    println!("{} photo(s) RAW dans {}\nLes originaux ne sont pas modifiés.\n", total, root.display());
    let (mut n, start) = (0, Instant::now());
    let mut sum = Summary::default();
    for photos in nights.values() {
        let before = sum.done;
        let s = night::process(photos, options, |path, result| {
            n += 1;
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            match result {
                Ok(true) => println!("[{}/{}] {}", n, total, name),
                Ok(false) => println!("[{}/{}] {} : déjà faite", n, total, name),
                Err(e) => println!("[{}/{}] {} : ÉCHEC, {}", n, total, name, e),
            }
        });
        sum.done += s.done;
        sum.already += s.already;
        sum.failed += s.failed;
        if sum.done > before || s.already > 0 {
            println!("Résultats : {}", photos[0].with_file_name(OUTPUT).display());
        }
    }
    let secs = start.elapsed().as_secs();
    println!("\nTerminé en {} min {:02} s : {} faite(s), {} déjà faite(s), {} échec(s).", secs / 60, secs % 60, sum.done, sum.already, sum.failed);
    Ok(sum.failed == 0)
}

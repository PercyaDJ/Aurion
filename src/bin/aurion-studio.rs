//! Aurion Studio, for a computer (Windows or Linux). Started alone (double
//! click): a window, see `studio::server`. With photos: a plain command, see
//! `cli::denoise_photos`.

use clap::Parser;

fn main() {
    if std::env::args_os().len() > 1 {
        let failed = aurion::cli::denoise_photos::run(&aurion::cli::denoise_photos::Args::parse());
        std::process::exit((failed > 0) as i32);
    }
    hide_console();
    // For the tests: no browser opened
    let open = std::env::var_os("AURION_STUDIO_SANS_FENETRE").is_none();
    let done = tokio::runtime::Runtime::new().map_err(Into::into).and_then(|rt| rt.block_on(aurion::studio::server::run(open)));
    if let Err(e) = done {
        eprintln!("Aurion Studio n'a pas pu démarrer : {e}");
        std::process::exit(1);
    }
}

/// A double click opens a black window that only this program uses: closed.
/// Started from a terminal, it stays.
fn hide_console() {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetConsoleProcessList(list: *mut u32, count: u32) -> u32;
            fn FreeConsole() -> i32;
        }
        let mut list = [0u32; 2];
        // SAFETY: the buffer holds the two entries announced; no other argument.
        unsafe {
            if GetConsoleProcessList(list.as_mut_ptr(), 2) == 1 {
                FreeConsole();
            }
        }
    }
}

//! Photo tool for a computer (Windows or Linux), see `cli::denoise_photos`.

use clap::Parser;

fn main() {
    let failed = aurion::cli::denoise_photos::run(&aurion::cli::denoise_photos::Args::parse());
    std::process::exit((failed > 0) as i32);
}

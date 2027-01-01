use bridge_relay::{parse_cli_args, run_cli};

#[tokio::main]
async fn main() {
    let args = match parse_cli_args(std::env::args().skip(1)) {
        Ok(parsed) => parsed,
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(2);
        }
    };
    if let Err(err) = run_cli(args).await {
        eprintln!("{err:#}");
        std::process::exit(1);
    }
}

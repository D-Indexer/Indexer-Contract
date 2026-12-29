use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "folder", about = "Safe, scriptable Folder contract operations")]
struct Cli { #[command(subcommand)] command: Command, #[arg(long)] dry_run: bool }

#[derive(Subcommand)]
enum Command {
    Claim { name: String },
    Mint { file: String },
    Verify { name: String },
    Admin { #[arg(value_name = "OP")] operation: String },
    Recovery { #[arg(value_name = "OP")] operation: String },
}

fn main() {
    let cli = Cli::parse();
    if cli.dry_run { println!("dry-run: {:?}", std::mem::discriminant(&cli.command)); }
    else { println!("folder: operation queued; configure a deployment and signer first"); }
}

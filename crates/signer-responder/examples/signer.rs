//! `cargo run -p edw-signer-responder --example signer -- <phrase file> <reply file>`

use std::{env, error::Error, fs, io};

use edw_signer_responder::{Action, PendingRequest, RequestError, seed_identity};

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args().skip(1);
    let phrase_file = args.next().ok_or("pass a phrase file")?;
    let reply_file = args.next().ok_or("pass a reply file")?;
    let seed = bip39::Mnemonic::parse(fs::read_to_string(phrase_file)?.trim())?.to_seed("");

    eprintln!("Paste the request:");
    let mut request = String::new();
    io::stdin().read_line(&mut request)?;
    let reply = answer(request.as_bytes(), &seed).or_else(|error| {
        eprintln!("Refused: {error}");
        error.reply().ok_or(error)
    })?;
    fs::write(&reply_file, reply)?;
    eprintln!("Wrote the reply to {reply_file}.");
    Ok(())
}

fn answer(request: &[u8], seed: &[u8; 64]) -> Result<Vec<u8>, RequestError> {
    let request = PendingRequest::decode(request)?;
    match request.action() {
        Action::Pair => eprintln!("Pair with {}", seed_identity(seed)?),
        action => eprintln!("{action:#?}"),
    }
    if approved() {
        request.approve(seed)
    } else {
        request.decline()
    }
}

fn approved() -> bool {
    eprintln!("Approve? Type y or n.");
    io::stdin()
        .lines()
        .map_while(Result::ok)
        .find_map(|line| match line.trim() {
            "y" => Some(true),
            "n" => Some(false),
            _ => None,
        })
        .unwrap_or(false)
}

use std::pin::Pin;

use bip39::Mnemonic;
use dioxus::prelude::*;
use edw_signer_responder::seed_identity;
use tokio::task::spawn_blocking;
use zeroize::Zeroizing;

mod vault;

const WORDS: usize = 24;
const STYLE: &str = "
    body { font: 18px sans-serif; margin: 0; padding: 64px 20px; }
    button { width: 100%; padding: 16px; font-size: 18px; }
    ol { columns: 2; line-height: 1.8; user-select: none; }
    p { overflow-wrap: anywhere; }
";

type Error = Box<dyn std::error::Error + Send + Sync>;
type Work = Pin<Box<dyn Future<Output = Result<Screen, Error>>>>;

#[derive(Clone)]
enum Screen {
    NoSeed,
    Words(Mnemonic),
    Seed { address: Option<String> },
}

fn main() {
    dioxus::launch(App);
}

#[component]
fn App() -> Element {
    let mut error = use_signal(|| None::<String>);
    let mut screen = use_signal(|| match vault::has_seed() {
        Ok(false) => Screen::NoSeed,
        _ => Screen::Seed { address: None },
    });
    let mut show = move |result: Result<Screen, Error>| match result {
        Ok(next) => {
            error.set(None);
            screen.set(next);
        }
        Err(failure) => error.set(Some(failure.to_string())),
    };
    let mut busy = use_signal(|| false);
    let mut run = move |work: Work| {
        if !busy() {
            busy.set(true);
            spawn(async move {
                show(work.await);
                busy.set(false);
            });
        }
    };

    rsx! {
        style { {STYLE} }
        h1 { "EDW Signer" }
        match screen() {
            Screen::NoSeed => rsx! {
                p { "This phone has no seed yet." }
                button { onclick: move |_| show(create()), "Create a seed" }
            },
            Screen::Words(mnemonic) => rsx! {
                p { "Write these words down in order and keep them somewhere safe. They are shown only once. If you lose this phone, they are the only way to get your funds back." }
                ol {
                    for word in mnemonic.words() {
                        li { "{word}" }
                    }
                }
                button {
                    onclick: move |_| run(Box::pin(seal(mnemonic.clone()))),
                    "I wrote them down"
                }
            },
            Screen::Seed { address } => rsx! {
                p { "Your seed is locked by this phone's secure chip." }
                if let Some(address) = address {
                    p { "Its first address is {address}." }
                }
                button { onclick: move |_| run(Box::pin(address_of_seed())), "Show my first address" }
            },
        }
        if let Some(error) = error() {
            p { "Error: {error}" }
        }
    }
}

fn create() -> Result<Screen, Error> {
    Ok(Screen::Words(Mnemonic::generate(WORDS)?))
}

async fn seal(mnemonic: Mnemonic) -> Result<Screen, Error> {
    let entropy = Zeroizing::new(mnemonic.to_entropy());
    spawn_blocking(move || vault::seal(&entropy)).await??;
    Ok(Screen::Seed { address: None })
}

async fn address_of_seed() -> Result<Screen, Error> {
    let entropy = spawn_blocking(vault::open).await??;
    let seed = Zeroizing::new(Mnemonic::from_entropy(&entropy)?.to_seed(""));
    let address = Some(seed_identity(&seed)?.to_string());
    Ok(Screen::Seed { address })
}

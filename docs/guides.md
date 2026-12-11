# Getting started

Enter the development shell using nix

```bash
nix develop --extra-experimental-features "nix-command flakes"
```

You can run edw commands, alongside common commands, using the provided [justfile](../justfile). The most straightforward way to get started using the CLI is to run commands via `just`. To see a list of available commands, run:

```bash
just --list
```

For more information on the CLI, see [docs/cli](./cli.md).

## Create a profile

```bash
# creates and unlocks a datastore on Sepolia
just run unlock --network sepolia
```

```bash
# generates a new profile using a random seed phrase. You are prompted to name the profile
just run profile new --new-phrase
```

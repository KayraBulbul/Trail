# Packaging and publishing

Publishing a GitHub release triggers `.github/workflows/publish.yml`. Each target runs only when its repository secret is configured, so missing secrets skip without failing the workflow.

## One-time setup

1. **crates.io (`trail-cli`).** Create a crates.io API token with publish permissions and add it as the `CARGO_REGISTRY_TOKEN` repository secret.
2. **Homebrew (`KayraBulbul/homebrew-tap`).** Create a public GitHub repository named `KayraBulbul/homebrew-tap` and initialize it with a README so its default branch exists. Create a fine-grained personal access token with Contents read/write access on `KayraBulbul/homebrew-tap` and add it as `HOMEBREW_TAP_TOKEN`.
3. **AUR (`trail-bin`).** Generate a dedicated Ed25519 SSH key pair, add the public key to your AUR account, and add the private key as `AUR_SSH_PRIVATE_KEY`. Optional: set `AUR_GIT_NAME` and `AUR_GIT_EMAIL` repository variables for commit authorship.

## Re-running a release

To publish an existing tag after adding secrets, run the **Publish packages** workflow manually from the Actions tab with the tag name (for example `v1.2.1`). Every target checks whether the version is already up to date before pushing.

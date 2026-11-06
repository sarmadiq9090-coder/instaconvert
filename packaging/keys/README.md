# Release-signing public keys

Every `*.pub` file here (a `minisign.pub`) is compiled into the app as a trusted
key (`crates/platform/build.rs`). **While this folder has no `.pub` file, the
updater and the model downloader refuse everything (fail closed)** and the
release workflow publishes no manifest.

Setting up signing (the owner, once, no PC needed):

1. On github.com open the repository → Code → Codespaces → create a codespace.
2. In its terminal: `sudo apt-get install -y minisign && minisign -G -W -p minisign-primary.pub -s minisign-primary.key`
   (`-W`: no password; the GitHub secret store protects it).
3. Repository Settings → Environments → `release` → Add secret `MINISIGN_SECRET_KEY`
   = the whole content of `minisign-primary.key`. Then delete the codespace.
4. Commit `minisign-primary.pub` into this folder (through a Claude PR).

A second, offline backup key may be added the same way (`minisign-backup.pub`);
its secret stays in the owner's password manager.

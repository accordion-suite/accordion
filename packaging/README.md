# Packaging

Files for installing Accordion on a Linux machine as a system service, and the Debian package that installs them ([decision 9](../docs/decisions/0009-releases-and-installing.md)).

| File | Installed as | What it does |
|---|---|---|
| `systemd/accordion.service` | `/usr/lib/systemd/system/accordion.service` | Starts Accordion when the machine starts, and restarts it if it stops unexpectedly |
| `systemd/accordion-workers.socket`, `accordion-workers.service` | `/usr/lib/systemd/system/` | The worker service, which runs the programs that read people's files, each job as a user of its own ([decision 29](../docs/decisions/0029-sandboxing-workers-without-landlock.md)) |
| `systemd/accordion.sysusers` | `/usr/lib/sysusers.d/accordion.conf` | Creates the `accordion` user that Accordion runs as |
| `debian/postinst`, `prerm`, `postrm` | Package scripts | Create the user, start the service when installed, stop it when removed, and turn it off when purged |
| `debian/copyright` | `/usr/share/doc/accordion/copyright` | Accordion's and restic's licenses |
| `install.sh` | Not installed | The install command's script, which downloads, checks, and installs the package for the machine |
| `third-party-licenses.py` | `/usr/share/doc/accordion/third-party-licenses.txt` | Collects the licenses of the Rust libraries built into Accordion, the web app's libraries and fonts, and whisper.cpp |
| `web-commit` | Not installed | The commit of [`accordion-web`](https://github.com/accordion-suite/accordion-web) that the package's web app is built from. `scripts/pin-versions.sh` writes it. |

The package also includes [restic](https://restic.net) 0.19.1, the program that makes backups ([decision 8](../docs/decisions/0008-backups.md)), as `/usr/lib/accordion/restic`. It's kept apart from any restic your distribution installs, so Accordion always runs the version it was tested with. Backups to another computer over SFTP also need OpenSSH's client, which the package recommends.

It also includes whisper.cpp 1.9.5, which transcribes voice memos when an admin turns transcripts on ([decision 33](../docs/decisions/0033-transcribing-voice-memos.md)), as two programs: `/usr/lib/accordion/whisper` for processors with AVX2 or ARM's dot product instructions, such as a Raspberry Pi 5, and `/usr/lib/accordion/whisper-baseline` for older ones. The server picks one as it starts. Each is one static program, so it needs no libraries. The speech models aren't in the package: the server downloads the one the admin chooses from Accordion's `whisper-models-1` release, and checks it against the hash built into the server.

The web app ([decision 13](../docs/decisions/0013-the-web-app.md)) is in `/usr/lib/accordion/web`, where the server finds it. It's the same for both architectures. The server checks its files against `files.json` as it starts. Running the install command again puts back any that are missing or changed.

The package runs on Debian 12 or later, Ubuntu 24.04 or later, and Raspberry Pi OS based on Debian 12 or later, on x86_64 and ARM64.

## What the service does

- **Accordion runs as its own user,** `accordion`, never as root. Its data lives in `/var/lib/accordion`, which only that user can open, because it holds the database, the DNS token, and private keys.
- **It can use ports 80 and 443 -** Ports below 1024 normally need root. The service grants only the one capability that allows them, `CAP_NET_BIND_SERVICE`, and Accordion can't gain any other.
- **It can't touch the rest of the machine -** The service sees the system as read-only, can't see home folders, and can't load kernel modules, change the clock, or use most system calls. If Accordion were ever compromised, this limits what an attacker could reach.
- **Programs that read people's files run in a separate service,** `accordion-workers`. Each job runs as a user ID of its own, which owns nothing, sees only its own folder of the data folder, and has no network ([decision 29](../docs/decisions/0029-sandboxing-workers-without-landlock.md)).
- **It can write backups to disks mounted under `/media` or `/mnt`,** such as a USB disk, and nowhere else outside its data folder. Mount backup disks there, and make the backup folder writable by the `accordion` user.

## Building the packages

`scripts/build-packages.sh` builds `accordion_<version>_amd64.deb` and `accordion_<version>_arm64.deb` in `target/packages`, with `install.sh` and the `SHA256SUMS` of all three. The same commit gives the same files on any machine, which lets the developer check CI's release packages before signing them. For that, it needs:

- **The Rust version in `rust-toolchain.toml` -** rustup installs it.
- **zig 0.14.1 and cargo-zigbuild 0.23.4,** which build both architectures from one machine. Install cargo-zigbuild with `cargo install --locked cargo-zigbuild --version 0.23.4`.
- **An internet connection -** The script downloads Node.js 24.22.2 from nodejs.org, and checks it against the checksum Node.js published. It then fetches the web app's pinned commit from GitHub, installs its packages from npm, and builds it. `scripts/build-whisper.sh` downloads whisper.cpp's tagged commit and a pinned CMake release, checked against Kitware's hashes, and builds whisper.cpp with the same zig. Every computer uses this Node.js, rather than one already installed, because each Node.js build compresses the app's files a little differently.
- **The release key's public half** in `packaging/release-key.pem`, which goes into `install.sh`. To test with another key, set `ACCORDION_RELEASE_KEY` to its public PEM file.
- **A clone outside the workspace,** with no changes that aren't committed. In the workspace, Cargo builds your checkouts of the other repos instead of the versions in `Cargo.lock`.

```sh
git clone https://github.com/accordion-suite/accordion ~/accordion-release
cd ~/accordion-release
scripts/build-packages.sh
```

## Making a release

Each release is a tag on `main`, built by CI and signed on the developer's computer ([decision 9](../docs/decisions/0009-releases-and-installing.md#signing)). You need:

- **A release clone,** set up as in [Building the packages](#building-the-packages).
- **gh,** GitHub's command-line tool, signed in with `gh auth login`.
- **The release key's private half** in `~/.config/accordion/release-signing-key.pem`, or in the file that `ACCORDION_SIGNING_KEY` names, and its passphrase.

To make a release:

1. Set the version in `Cargo.toml`, and write the release notes in `packaging/release-notes/<version>.md`. Servers show the notes on their updates page, so keep them short and plain. [`packaging/update-json.py`](update-json.py) describes the file. Run `scripts/pin-versions.sh`, so the release has the latest pushed commit of each repo, including the web app. Commit the version, the notes, `Cargo.lock`, and `packaging/web-commit` without building in between, and push to `main`.
2. Tag the commit and push the tag:

   ```sh
   git tag -a v0.1.0 -m "Accordion 0.1.0"
   git push origin v0.1.0
   ```

   The release workflow builds the release files and creates a draft release. Only people who can push to the repo see drafts. The **Upgrade test** workflow runs on the tag too. Wait for it to pass before you sign, because once servers install a release that loses data, it can't be taken back.
3. In the release clone, check CI's files against a build of your own. The script checks out the tag, builds it, and compares:

   ```sh
   scripts/check-release.sh v0.1.0
   ```

4. Sign `SHA256SUMS`. openssl asks for the key's passphrase, and the script uploads the signature to the draft:

   ```sh
   scripts/sign-release.sh v0.1.0
   ```

5. Add anything more to the draft's notes on GitHub, then publish it, either as a pre-release or as the newest release. The install command's `releases/latest` address uses the newest release and skips pre-releases, and so do servers checking for updates. Testers can install a pre-release from its tag's own address, which the release notes give.

6. Publishing the release starts the **Container image** workflow, which builds [the image](#the-container-image) and pushes it as `ghcr.io/accordion-suite/accordion:<version>`. Once it finishes, update the Umbrel app in a clone of `accordion-umbrel` beside this repo:

   ```sh
   scripts/update-umbrel.py 0.1.0
   ```

   It looks the image up without signing in, as umbrelOS does, and checks it has `linux/amd64` and `linux/arm64`. Then it writes the version and the release's short notes into the app's manifest, and the image's tag and digest into its compose file, and runs the store's check. It refuses a version older than the app's. Commit the change as "Update Accordion to 0.1.0" and push it, which offers the update in every tester's umbrelOS dashboard. The first time, make the package public in its settings on GitHub first, or the script says it can't read the image.

To try the steps without releasing, open the **Release** workflow on the repo's **Actions** tab, and select **Run workflow**. Then give the run's ID, the number at the end of its address, to both scripts in place of the tag. The signed files stay in `target/release-check/ci`, ready for a test install.

## The container image

`container/` holds Accordion's container image, for umbrelOS ([decision 27](../docs/decisions/0027-running-on-umbrelos.md)) and other machines that run Docker.

| File | What it does |
|---|---|
| `container/Dockerfile` | Debian 13 with a signed release's `.deb` and every program it recommends, such as LibreOffice and ffmpeg |
| `container/start` | Starts the server or the worker service as user 1000, with only the capability each needs |
| `container/compose.yml` | Runs both on a Linux machine with Docker, laid out as the Umbrel app is, for trying an image |

The image is built only from a published, signed release: [`scripts/build-image.sh`](../scripts/build-image.sh) downloads its `.deb` files, `SHA256SUMS`, and `SHA256SUMS.sig`, and the build checks the signature against this repo's `release-key.pem` before it installs anything. To build one for your machine and load it as `accordion:<version>`:

```sh
scripts/build-image.sh 0.8.2
```

The same image runs both containers:

- **The server** uses the machine's network, as on other installs, so it can find its home address, ask the router for ports, and announce `accordion.local`. It keeps only `CAP_NET_BIND_SERVICE`, for Mail's ports below 1024.
- **The worker service** has no network and sees only `jobs/` in the data folder. It keeps `CAP_SETUID` and `CAP_SETGID`, to run each job as a user of its own ([decision 29](../docs/decisions/0029-sandboxing-workers-without-landlock.md)). Its memory is limited to 2 GB for all jobs together.
- **Both** have a read-only file system apart from their folders and `/tmp`, and can't gain privileges. They talk through a socket in a folder both mount. The worker service's `/tmp` allows running code, which Docker's `tmpfs` doesn't by default, because LibreOffice maps the code it makes through a file there.
- **Files and the data folder** are readable only by user 1000, as `UMask=0077` and `StateDirectoryMode=0700` make them on other installs.

The compose file sets what the Umbrel app needs:

- **Ports no app in Umbrel's store uses:** HTTP on 8580 (the dashboard's button), HTTPS on 9443, link sharing on 8444, and remote access on UDP 51822 (`ACCORDION_REMOTE_PORT`) until an admin chooses another. Mail's ports stay as they are.
- **`ACCORDION_UPDATED_BY=umbrel`:** umbrelOS installs updates from its App Store, so the Updates page and Server health send people there and nothing installs on its own. umbrelOS can't roll an update back, so the first start of a new version copies the database to `accordion-before-<version>.db` in the data folder, replacing the copy the version before made. To undo an update that went wrong, stop the app, replace `accordion.db` with the copy, delete `accordion.db-wal` and `accordion.db-shm`, and run the version before.

Docker gives a non-root user's processes none of the capabilities a compose file adds. So each container starts as root with only the ones it needs, and `start` switches to user 1000 with `setpriv`, keeping its capability as an ambient one.

## Testing updates

[`scripts/upgrade-test.sh`](../scripts/upgrade-test.sh) checks that a server's data survives updates ([decision 12](../docs/decisions/0012-updates.md#testing)). It installs the newest published release, adds an account, files, and a backup, then updates by hand and through the update helper, checking the data after each. Last, it tries a release that doesn't start, and checks that the helper rolls back. CI runs it on each push to `main` and each release tag, on x86_64 and ARM64. It takes about 20 minutes, mostly the helper's wait to see that a new version stays up.

To run it yourself, use a machine without Accordion, such as a throwaway virtual machine, because the test deletes Accordion and its data when it's done. It stops if Accordion is installed. Build the test releases from a release clone, then run them as root:

```sh
scripts/upgrade-test.sh build ~/upgrade-test
sudo scripts/upgrade-test.sh run ~/upgrade-test
```

The test releases are signed with a throwaway key that `build` makes, so they install only on the test machine.

## Installing a package

Install the package for your machine with apt, which also installs what it needs:

```sh
sudo apt install ./accordion_0.1.0_arm64.deb
```

Accordion starts right away, and every time the machine starts. Find the setup wizard's address and code in the log:

```sh
journalctl -u accordion
```

You can also show the code with this command:

```sh
sudo -u accordion env ACCORDION_DATA_DIR=/var/lib/accordion accordion setup-code
```

Run other `accordion` commands the same way, as the `accordion` user, so the files they create belong to the service.

To change a setting, such as `ACCORDION_ADDRESS`, run `sudo systemctl edit accordion` and add it under `[Service]`, for example `Environment=ACCORDION_ADDRESS=192.168.1.20`. Then run `sudo systemctl restart accordion`. `accordion --help` lists every setting.

To update, install the newer package the same way. Accordion restarts into the new version.

## Removing Accordion

```sh
sudo apt remove accordion
```

This stops Accordion and removes its programs, but **never deletes `/var/lib/accordion`**, even with `apt purge`. That folder holds everyone's files, the database, and the server's keys, and installing Accordion again uses it. If you don't need it, make sure you have a backup, then delete it with `sudo rm -r /var/lib/accordion`.

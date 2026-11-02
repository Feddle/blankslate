# Host setup for the loop-device tests

Reference copies of what the operator installs on the test machine (PRD §11, §13.4). Agents never install these; editing
them here changes nothing until the operator reinstalls.

```
sudo install -o root -g root -m 0755 scripts/host/blankslate-loop /usr/local/sbin/blankslate-loop
sudo install -o root -g root -m 0440 scripts/host/sudoers-blankslate-loop /etc/sudoers.d/blankslate-loop
sudo visudo -c
```

The installed copy is the one that runs; `cmp scripts/host/blankslate-loop /usr/local/sbin/blankslate-loop` shows whether
they match. The user name in both files is this machine's (`noble-four`).

## Real-device run

The real helper and its polkit action are installed by hand with sudo (no sudoers rule). Reference copy:
`scripts/host/install-helper`. Agents never run `install` or `uninstall`.

Build from a clean checkout, in this order (the app embeds `app/dist`):

```
(cd app && bun install --frozen-lockfile && bun run build)
cargo build --release -p blankslate -p blankslate-helper
cargo build --release -p blankslate-app --features custom-protocol
```

The binaries are in the checkout's own target dir:

```
T=$(scripts/target-dir resolve)
ls "$T/release/blankslate" "$T/release/blankslate-helper" "$T/release/blankslate-app"
```

Check the helper (no root; refuses a `test-devices` build), then install it:

```
scripts/host/install-helper check "$T/release/blankslate-helper"
sudo scripts/host/install-helper install "$T/release/blankslate-helper"
```

`install` refuses a `test-devices` binary and refuses without root, both before copying anything. It puts the helper at
`/usr/libexec/blankslate/blankslate-helper` (0755 root:root) and `packaging/polkit/org.blankslate.wipe.policy` at
`/usr/share/polkit-1/actions/` (0644), then prints both paths and the helper's sha256; compare it with
`sha256sum "$T/release/blankslate-helper"`. `sudo scripts/host/install-helper uninstall` removes both.

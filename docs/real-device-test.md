# Real-device test on a laptop (M2 exit review)

This is the hands-on test that closes M2 (PRD §12, story 9; bead bs-i6ln). It runs on a real Linux laptop with real
USB sticks and SD cards, not on the VM. The design is in `plans/m2-desktop-app/implementation-plan.md`, section "X".
This file is the step-by-step version of it.

You do every step. Paste the results into the mayor session, and the mayor writes them up in
`plans/m2-desktop-app/exit-review.md`. A results template is at the end.

> **This tool erases disks.** Use only sticks and cards that hold nothing you need. Before every wipe, read the
> device's model and size on the confirmation screen. Unplug any USB drive you care about (backup disk, installer
> stick) before you start, and keep it unplugged until the test is over.

## What you need

- A laptop running Ubuntu 24.04 or later, or another distro with WebKitGTK 4.1, in a normal desktop session. GNOME
  includes the polkit agent that the password prompts need.
- At least 3 USB sticks you can erase. One of them should be slow or small (8-32 GB), because the `dd` comparison
  writes it end to end.
- A USB SD card reader and 2 SD cards, for the card swap test (step 5). A built-in SD slot works too, if the laptop
  has one.
- A USB hub, if the laptop has fewer than 3 free ports.
- About 10 GB of free disk for the build, and 1.5-3 hours, depending on stick sizes.

## 1. Set up (once)

System packages:

```
sudo apt install build-essential pkg-config libssl-dev libudev-dev libwebkit2gtk-4.1-dev libgtk-3-dev \
  librsvg2-dev libayatana-appindicator3-dev libsoup-3.0-dev libjavascriptcoregtk-4.1-dev sysstat git curl unzip
```

Rust and Bun, installed as your user (no root):

```
curl -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain stable --profile minimal --no-modify-path
curl -fsSL https://bun.sh/install | bash
export PATH="$HOME/.cargo/bin:$HOME/.bun/bin:$PATH"
```

Get the code at the commit under review (the repository is private, so use your GitHub login):

```
git clone https://github.com/Feddle/blankslate.git && cd blankslate
git checkout d561e8a        # main's tip at the time of writing: use the commit the mayor names
```

You don't need the loop-device wrapper in `scripts/host/` or `scripts/verify` for this test. Those are for automated
tests on the VM.

## 2. Build the release binaries and install the helper

From the repository root:

```
(cd app && bun install --frozen-lockfile && bun run build)
cargo build --release -p blankslate -p blankslate-helper
cargo build --release -p blankslate-app --features custom-protocol
T=$(scripts/target-dir resolve)
ls -l "$T/release/blankslate" "$T/release/blankslate-helper" "$T/release/blankslate-app"
sha256sum "$T/release/blankslate-helper"
```

Check the helper, then install it. This puts the helper at `/usr/libexec/blankslate/` and the polkit action at
`/usr/share/polkit-1/actions/`:

```
scripts/host/install-helper check "$T/release/blankslate-helper"
sudo scripts/host/install-helper install "$T/release/blankslate-helper"
```

`install` prints a sha256. It must match the `sha256sum` above. To remove both files after the test, run
`sudo scripts/host/install-helper uninstall`.

To make the rest easier to type:

```
alias bs="$T/release/blankslate"
```

**Record:** the commit, the helper's sha256, and the three binary sizes from `ls -l` (PRD §3.4 sets a budget of
20 MB installed). Also record the stripped size: `strip -o /tmp/bs-app "$T/release/blankslate-app" && ls -l /tmp/bs-app`,
and the same for the other two.

## 3. Check what the tool sees (before any wipe)

Plug in the sticks you'll erase, then run:

```
lsblk -d -o NAME,TRAN,RM,SIZE,MODEL
bs list --all
```

Check that:

- the laptop's own disk (NVMe or SATA) is in the **Protected** group, with a reason;
- every test stick is under **Removable**, and a mounted stick shows as blocked with a hint to Unmount.

Then run `bs unmount <device>` on one mounted stick, run `bs list` again, and check that the stick is now wipeable.

**Record:** both outputs, and whether the internal disk is Protected.

## 4. CLI: a parallel wipe with full verify

Wipe 3 or more sticks at once. Name each one by its tag suffix or kernel name, as `bs list` shows them:

```
bs wipe sdb sdc sdd          # zero, full verify by default
echo "exit=$?"
```

Read the confirmation (model and size of each stick) before you confirm. A password prompt appears, because the
helper runs as root through pkexec. All jobs should complete and pass verify, with exit 0.

Then run one wipe with random data on one stick:

```
bs wipe --method random sdb
echo "exit=$?"
bs history
```

**Record:** the summary lines from both wipes, the two exit codes, and `bs history`. The history file is
`~/.local/share/blankslate/history.jsonl`.

## 5. Pull a stick mid-wipe (bead bs-ranv)

Start a wipe on 3 or more sticks. While the first pass is running (around 20-50%), pull one stick out:

```
bs wipe sdb sdc sdd
echo "exit=$?"
```

Expected: the pulled stick's job ends as **removed**, the others complete, and the exit code is 1. `bs history` shows
the removed job.

**Record:** the output, the exit code, and the history lines for that run.

## 6. Card swap (bead bs-szur)

With the SD card reader plugged in and card A inserted (say it is `sde`):

```
cat /sys/block/sde/diskseq        # card A
# take card A out and put card B in, in the same reader
cat /sys/block/sde/diskseq        # card B
```

Then do the same with a USB stick: read its `diskseq`, unplug it, plug it back in, and read it again (its name may
change).

Then the real test, with card A in the reader:

```
bs wipe sde
```

At the confirmation prompt, don't answer yet. Swap card A for card B, then confirm. Expected: the wipe is refused
because the device changed (the message says the fingerprint differs), it exits non-zero, and card B is not touched.
If card B gets wiped instead, that's a finding: say so.

**Record:** the four `diskseq` values, and whether the swapped card was refused, with the output.

## 7. The app

Start it from a terminal so you can see its messages: `"$T/release/blankslate-app"`. Then go through these in order:

1. **Plug in:** cards for the sticks appear without a restart. Unplug one and its card goes away.
2. **Unmount:** a mounted stick shows a blocked card with Unmount. Press it, and the card becomes selectable.
3. **Parallel wipe:** select 3 or more, confirm, and watch the 5 s countdown and then the progress rings. One password
   prompt should appear.
4. **Cancel one:** cancel one job mid-wipe. It ends as cancelled (partially erased) and the others continue.
5. **Done:** the Done screen shows every outcome.
6. **History:** it shows the CLI wipes from steps 4-6 and the app's wipes.
7. **Settings:** switch the theme, and turn reduce motion on and off.
8. **One authorisation for two batches:** start a second batch more than 5 minutes after the first one ended. No new
   password prompt should appear.
9. **Closing during a wipe:** start a batch and close the window. Pick **Keep wiping**, and the window stays and the
   wipe continues. Close again and pick **Close and cancel**: the jobs cancel, settle and appear in History.

If no password prompt appears and the app says it is not authorised, the session has no polkit agent: note it.

**Record:** each item as OK, or what happened instead, plus anything the terminal printed.

## 8. Performance figures (PRD §3.4)

These are recorded, not pass/fail. If the laptop has suspended since boot, reboot before you start this section,
because the timing log and udev use different clocks.

**Throughput.** On the smallest stick, compare `dd` with blankslate. **Check the device name twice: `dd` erases
whatever you point it at.**

```
lsblk -d -o NAME,TRAN,SIZE,MODEL /dev/sdX
sudo dd if=/dev/zero of=/dev/sdX bs=4M oflag=direct status=progress
time bs wipe --verify none sdX
```

Record `dd`'s MB/s (it prints its own) and blankslate's: the stick size divided by the wall time `time` prints, minus
the 5 s countdown and the time you took to confirm. If blankslate prints a rate itself, record that too.

**App start and hotplug timing.** With no test stick plugged in:

```
udevadm monitor --kernel --udev --subsystem-match=block > udev.log 2>&1 &
BLANKSLATE_TIMING=1 "$T/release/blankslate-app" 2> timing.log
```

Keep the window visible, in front and on the **Devices** screen the whole time. Plug in a stick, wait 5 s, unplug it,
and repeat 3 times. Then turn on reduce motion in Settings, go back to Devices, and do 3 more. Close the app, then
`kill %1` to stop `udevadm`. Send both files, `timing.log` and `udev.log`, and the mayor will work out the figures
(start to list: 1 s budget; hotplug to card: 500 ms budget).

**CPU and memory during a parallel wipe.** While the app wipes 3 or more sticks, in another terminal:

```
pidstat -p "$(pidof blankslate-app)" 1 10
grep VmRSS /proc/$(pidof blankslate-helper)/status
uptime
```

Record the CPU % (budget: 5% of one core) and the helper's RSS divided by the number of active sticks (budget:
16 MiB per stick).

## 9. Look and feel

Look at the real window in both themes and at a couple of window sizes. Note anything you'd like changed. Each change
becomes a bead before M2 closes, or you defer it to M3.

## 10. Clean up

```
sudo scripts/host/install-helper uninstall
```

## Results template

Copy this, fill it in, and paste it into the mayor session along with the outputs it asks for:

```
Laptop / distro / kernel:
Commit, helper sha256:
Binary sizes (as built / stripped):
3  internal disk Protected? unmount OK?
4  CLI parallel zero+verify: OK? exit=   | random: OK? exit=
5  pull mid-wipe: pulled job removed? others OK? exit=
6  diskseq card A/B:     stick before/after:     swapped card refused?
7  app: 1 plug  2 unmount  3 parallel  4 cancel  5 done  6 history  7 settings  8 one auth  9 close
8  dd MB/s:     blankslate MB/s:     CPU %:     helper RSS / sticks:     (timing.log + udev.log attached)
9  look: OK / changes:
```

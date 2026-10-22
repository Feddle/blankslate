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

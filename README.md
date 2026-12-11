# GTA6-Discord

Shows **Grand Theft Auto VI** on your Discord profile while you play on this PC:

- the game's name and icon, with a timer;
- `Last mission: …`, once the game has saved since you started it;
- `In menus` while you are on the map, in the pause menu or loading (needs DLSS frame generation).

It is one small program for Windows 10 and 11 (64-bit) that needs nothing else installed.

**[Download the newest version](https://github.com/williamm0/gta6-discord-presence/releases/latest)** (`GTA6-Discord.exe`)

## How to use

1. Put `GTA6-Discord.exe` in a folder of its own and have the Discord app open.
2. Start it, then start the game as you always do. Nothing opens: it waits in the background.

It closes by itself when no game has run for 30 minutes. To try it without the game, run
`GTA6-Discord.exe --test`: it shows the game on your profile for 60 seconds. What it did is in
`presence.log`, beside it.

If you'd like it to open your launcher too, make a file `launcher-path.txt` beside it with the launcher's
full path (see [launcher-path.example.txt](launcher-path.example.txt)). It then closes 30 seconds after
the launcher and the game have both closed (with a `.cmd` file, still 30 minutes after the game).

In Discord, *Settings > Activity Privacy* decides whether others see it.

## Launchers

It looks for a running `larp.exe run … --execute` (or another program running the game the same way), so it
doesn't matter how that was started.

- **Tested in real play:** one launcher based on larp-dilih, with the earlier C# version of this program.
- **Expected to work,** going by how they start the game: larp-dilih 1.1 and 1.3.2, Gimzzy-Larp (an older
  and a newer version) and CNF larp, from their launcher or their `.cmd` files.

This Rust version was tested with the real Discord app and a pretend game. If it doesn't see your game,
please open an issue.

## What it reads

- the list of running programs, and how they were started, to find the game;
- the titles and times in the game's `Save Game Header` files, never the saves themselves;
- the log of the launcher or game, for `In menus` and to find the saves.

It changes none of them, and doesn't touch the game or its memory. It talks only to the Discord app on your PC, which
shows the result to others. It uses no login, no token and no network connection of its own.

## Limits

- It shows the last mission that was *saved*, not the one you are playing.
- Discord shows it as played on a desktop PC.
- `larp.exe` started as administrator: the title and timer only.

## Malware scans

Version 1.0.0, scanned on 11 December 2026. SHA-256 of `GTA6-Discord.exe`:
`5c6772591da8bd90250860dc1738897c977f85281035fc93eb3161a218eb1712`

| Scanner | Result |
|---|---|
| [VirusTotal](https://www.virustotal.com/gui/file/5c6772591da8bd90250860dc1738897c977f85281035fc93eb3161a218eb1712) | **4 of 69 engines flag it**; 65 don't |
| [ClamAV, on GitHub](https://github.com/williamm0/gta6-discord-presence/actions/runs/48843467235) | Nothing found |
| [Microsoft Defender, on GitHub](https://github.com/williamm0/gta6-discord-presence/actions/runs/48843467235/job/150189388257) | Nothing found (but see below) |

The four are CrowdStrike Falcon (`Win/malicious_confidence_60%`), DeepInstinct, SecureAge and Microsoft
(`Trojan:Win32/Wacatac.B!ml`). The `!ml` in Microsoft's name means machine learning: a guess from how a file
looks, not a match with known malware. We believe these are false alarms: the program is new, unsigned
and looks at which programs are running to find the game. But that is our word. The source is all here,
so you can read it and build it yourself. **Don't turn off your antivirus for this.** Windows may
block the download; VirusTotal's numbers can change over time.

Releases are built from this source by [GitHub Actions](.github/workflows/release.yml). That workflow runs
ClamAV on the program and stops if it finds something or can't scan. No scan proves that a file is safe, but
you can check that your download is the file that was built there:

- **Checksum:** `Get-FileHash GTA6-Discord.exe` in PowerShell must give the SHA-256 in `SHA256SUMS.txt`
  of the same release.
- **Origin:** with the [GitHub CLI](https://cli.github.com),
  `gh attestation verify GTA6-Discord.exe --repo williamm0/gta6-discord-presence`.

The program is new and not signed, so Windows SmartScreen may warn about it. If you'd rather not trust the download,
build it yourself.

## Building

With [Rust](https://rustup.rs) (it uses no other packages):

    cargo test
    cargo build --release

The program is then `target\release\GTA6-Discord.exe`. To keep the names of your own folders out of it, build as
the releases are, in PowerShell:

    cargo rustc --release --bin GTA6-Discord -- "--remap-path-prefix=$PWD=."

`cargo test --features test-copy --test end_to_end` also tests a copy against a pretend Discord and game
(about five minutes).

## License

[MIT](LICENSE). Unofficial; not affiliated with Rockstar Games, Take-Two or Discord.

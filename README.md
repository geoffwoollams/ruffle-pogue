<p align="center"><img src=".github/ruffle-pogue.svg" width="128" alt=""></p>

<h1 align="center">ruffle-pogue</h1>

<p align="center"><i>Flash and Shockwave games for Pogue.</i></p>

Runs Flash games, and some Shockwave games, for [Pogue](https://github.com/geoffwoollams/pogue), without a browser. The game opens in a window of its own, with its own
name, and the program ends when the game does.

It is one program for 64-bit Linux (glibc 2.35 or later) on x86-64. It needs Vulkan or OpenGL, and a kernel with Landlock (5.13 or
later).

A game runs shut in: it has no network, opens no links or programs, and of your files reads only those in its own folder and its own saves. Games that
need a server don't work. Where the computer can't shut a game in, it isn't started.

## Using it

```
ruffle-pogue launch "My Game.swf" --set quality=high
```

It plays `.swf` files, `.dcr`, `.dir` and `.dxr` files, and projectors (`.exe` files with a movie in them: the movie is taken out, and the
program itself is never run). Shockwave games are experimental: some work only in part or not at all, above all those in three dimensions, whose
physics is missing. Text in a Shockwave game is shown in fonts of your computer and not in those the game brings with it, so it can look different.

The menu (volume, screenshot, quit, and what the game itself adds to it) opens with View+B on a controller or Shift+Esc. F11 or Alt+Enter goes in and
out of full screen. The other commands, and the keys on a controller, are in [Using it without Pogue](https://github.com/geoffwoollams/ruffle-pogue/wiki/Using-it-without-Pogue), all the settings in
[Settings](https://github.com/geoffwoollams/ruffle-pogue/wiki/Settings), and help in [Troubleshooting](https://github.com/geoffwoollams/ruffle-pogue/wiki/Troubleshooting).

## Licences

ruffle-pogue's own work is under the GNU General Public License 3.0 or later ([LICENSE](LICENSE)), and the program as a whole under version 3,
as the part that plays Shockwave games is. A release has the licences of
everything in it in `THIRD-PARTY`, and all the source beside it.

One term is added under section 7(b) of the GPL 3: the attribution **"Based on ruffle-pogue by Geoff Woollams,
https://github.com/geoffwoollams/ruffle-pogue"** must be kept in every copy, modified version and work based on it. [NOTICE](NOTICE)
says where. It is for ruffle-pogue's own work, not for that of others.

The source of what it is made from is in `upstream/`, as its authors have it but without some parts, whole files and pieces of files
([upstream.txt](upstream.txt) lists them), each part under its own licence. Our changes to it are in `patches/`.

## Thanks

Flash games are played by [Ruffle](https://ruffle.rs), under the MIT licence or the Apache License 2.0, and Shockwave games by
[DirPlayer](https://github.com/igorlira/dirplayer-rs), under the GNU General Public License 3.0. Adobe's own players aren't in this repository or
its releases, and no games are. Flash and Shockwave are trademarks of Adobe, which has no part in this project.

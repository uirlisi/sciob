# Sciob

<i>[ʃcɯ̽bˠ] · Irish: “Snatch”</i>  
A small Windows 11 app for downloading videos from YouTube, Facebook, X (Twitter), Rumble, BitChute, Odysee, and, if you allow it, many other sites. Paste links, choose a folder, press Download.

The downloading is done by [yt-dlp](https://github.com/yt-dlp/yt-dlp). `Sciob` gets it for you, keeps it up to date, and explains in plain words what went wrong when a download fails.

## Installing

1. Run the installer, `sciob_<version>_x64-setup.exe`. It installs for your user only and needs no administrator rights. The app isn't code-signed, so Windows may warn about an unknown publisher.
2. On first use, `Sciob` offers to download `yt-dlp` (about 25 MB, from its official GitHub page).
3. Open **Setup** to check that `Deno` and `FFmpeg` are there. YouTube needs `Deno` for most formats, and `FFmpeg` joins picture and sound. If any are missing, **Install** gets it through winget.

## UI overview

From top to bottom:

| | |
|---|---|
| **Links box** | Paste any number of links, one per line. |
| **Setup** | Shows whether `yt-dlp`, `Deno` and `FFmpeg` are installed and up to date. Also holds the cookies files, the **Allow other sites** switch (see below), the theme and, under **About `Sciob`**, the version you have. |
| **Download** | Adds the links to the list and starts. `Ctrl+Enter` in the links box does the same. |
| **Save to** | The target folder for downloads. Click the dropdown to see favorites and recent folders. The star next to the dropdown adds the current folder to the list of favorites. |
| **Format** | The type of file, see below. |
| **Up to** | The largest video resolution to download. Doesn't apply to audio. |
| **Checkboxes** | Extras and behavior, see below. |
| **Advanced** | Extra [yt-dlp options](https://github.com/yt-dlp/yt-dlp#usage-and-options). They override the ones above. |
| **Downloads** | The list, with the progress of each download and buttons to cancel it, try again or show the file in its folder. |

`Sciob` remembers your choices instantly as you make them. While you can change these settings at any time, changes do not apply to the links that are already being downloaded.

### Formats

| | |
|---|---|
| **MP4 video** | Plays almost everywhere. YouTube offers the widely supported H.264 only up to 1080p; above that, MP4 files contain VP9 or AV1, which older players may not know. |
| **MKV video** | The best quality on offer, whatever the codec. |
| **MP3 audio only** | Just the sound, for any player. |
| **M4A audio only** | Just the sound, usually without converting it again, which keeps the original quality. |

### Checkboxes

| | |
|---|---|
| **Subtitles** | Adds subtitles to the video file when the site provides them, in the languages you list in the box that appears. **Include automatic ones** also takes computer-made subtitles. |
| **Thumbnail as cover** | Stores the video's preview picture in the file. |
| **Video details** | Stores the title, channel, date and description in the file. |
| **Chapters** | Stores the video's chapters in the file, so a player can jump between them. |
| **Whole playlist** | Downloads everything in a playlist or channel, see [Playlists and channels](#playlists-and-channels). |
| **Cut out sponsor segments** | YouTube only. Removes the parts that viewers have marked on [SponsorBlock](https://sponsor.ajay.app). |
| **Use cookies** | Signs in with the cookies files chosen in Setup, see [Videos that need an account](#videos-that-need-an-account). |
| **Replace existing files** | Downloads a video again even if it's already in the folder. |
| **Wait for me to check names** | Holds each download until you press its individual **Download** button (in the bottom panel), or `Enter` in its name. Doesn't apply to whole playlists. |

## Using `Sciob`

Paste your links, choose a target folder and press **Download**. Links `Sciob` can't use stay in the box, along with the failure reason.

Downloads run one at a time. The bar on the taskbar button shows how far they are together.

### File names

`Sciob` shortens the video's title to a file name, without "(Official Video)", hashtags, emoji, and characters Windows doesn't allow. You can edit the name in the list at any time: while the video waits, while it downloads, or afterwards to rename the file. Emptying the box brings the suggestion back.

To find a title, `Sciob` asks YouTube's public title service. It asks `yt-dlp` instead if that has no answer, if there are extra options, and for all other sites.

### Playlists and channels

With **Whole playlist** off, a link to a video inside a playlist downloads only that video, and links to whole playlists or channels are refused. With it on, the files are named automatically and numbered in order.

This works for YouTube, BitChute, and Odysee. [Other sites](#other-sites) behave a little differently.

### When a download fails

**Why?** on its row explains what went wrong and what you can do. **Try again** continues from what was already downloaded; note, that in this case the options current options are used (not the ones the previous attempt was made).

If a site starts refusing because of too many requests or suspected automation, its other downloads are put on hold instead of failing one by one. If it only refuses some subtitles, the video is still downloaded and its row says so.

Unfinished files are kept in a `.sciob-tmp` folder inside the target folder. They are deleted when you cancel, remove the download from the list or close `Sciob`.

### Existing videos

The list of downloads isn't remembered after closing. However, `Sciob` does remember which file holds which video, so a video that's already in the folder isn't downloaded again. Renaming or moving a file outside original target destination makes `Sciob` forget it.  
**Replace existing files** option forces a download.

### Notes and edge cases

- **X:** a post with several videos gives one file for each, numbered at the end of the name. Paste links to posts, not profiles.
- **Rumble:** single videos only, not whole channels. Rumble refuses `yt-dlp`'s own way of connecting, so for this site `Sciob` uses `yt-dlp`'s option to connect like the Chrome browser.
- **Odysee:** often offers only the original upload, so the file can be larger than the quality you chose.

### Other sites

`yt-dlp` can download from many more sites. To try them, turn on **Allow other sites** in Setup. It's off at first, because `Sciob` wasn't tested with them.

- Not every site works, and explanations of failures are less specific.
- `Sciob` can't tell from the link whether it leads to one video or to a whole list. It downloads only the first video and says so, unless you tick **Whole playlist**.
- Live streams are refused, because they have no set end.
- There's no cookies file for these sites. If one refuses the download, typing `--impersonate chrome` under **Advanced** may help.
- A video that's a plain file on a web page isn't recognised when you download it again.

### Videos that need an account

Private, age-restricted, and some Facebook and X videos need a cookies file from a browser where you're signed in. Setup takes one each for YouTube, Facebook, and X and explains how to export it.  Choose the file there and tick **Use cookies**.

Note, that a cookies file works like a password. `Sciob` remembers only where it is. For each download it gives yt-dlp a temporary copy holding just that site's cookies, then deletes the copy. Your file is never changed.

## Where things are

Settings, the list of downloaded videos (`downloads.json`) and yt-dlp.exe are in `%LOCALAPPDATA%\io.github.uirlisi.sciob`. The uninstaller removes them if you tick "Delete the application data".

## Building

Needs [Rust](https://rustup.rs) with the Visual Studio C++ build tools, and the Tauri CLI (`cargo install tauri-cli --locked`). No Node.

Run these in the repo's main folder:

| Command | What you get |
|---|---|
| `cargo tauri dev` | `Sciob` opens for trying out changes. Saving a file in `ui/` reloads the page; saving a Rust file rebuilds and restarts the app. `Ctrl+C` in the terminal stops it. |
| `cargo test --manifest-path src-tauri/Cargo.toml` | The unit tests. |
| `cargo tauri build --debug --no-bundle` | A debug exe: `src-tauri/target/debug/sciob.exe` |
| `pwsh tools/build-installer.ps1` | The release exe, `src-tauri/target/release/sciob.exe`, and the installer, in `src-tauri/target/release/bundle/nsis` |

`cargo tauri dev` uses the same debug exe, but leaves it without its page, so afterwards it doesn't work by itself. Build the debug exe again if you want to keep one.

### Making a new version

1. Try your changes with `cargo tauri dev`.
2. Put the new version number in both `src-tauri/tauri.conf.json` and `src-tauri/Cargo.toml`.
3. Run the unit tests.
4. Close `Sciob` if you started it from the `target` folder. Otherwise the build stops with "Access is denied".
5. Build the installer with `pwsh tools/build-installer.ps1`. It's named after the version: `sciob_<version>_x64-setup.exe`.
6. Commit the changes, including `src-tauri/Cargo.lock`, which the build updates with the new number.

### Testing with separate settings

Set `SCIOB_DATA_DIR` to a folder to run a copy with its own settings and list of downloads.

### Where the code is

| | |
|---|---|
| `src-tauri/src/args.rs` | options > yt-dlp arguments |
| `src-tauri/src/names.rs` | titles > short, safe file names |
| `src-tauri/src/titles.rs` | looking up the titles of waiting videos |
| `src-tauri/src/finish.rs`, `library.rs` | naming and moving finished files, and remembering them |
| `src-tauri/src/diagnose.rs` | yt-dlp errors > explanations and fixes. <br>**Add new failure messages here**, with a test |
| `src-tauri/src/download.rs`, `job.rs` | running and stopping yt-dlp |
| `src-tauri/src/queue.rs`, `worker.rs` | what runs next, and running it |
| `src-tauri/src/engine.rs` | installing and updating yt-dlp.exe |
| `src-tauri/src/cookies.rs` | checking cookies files |
| `ui/` | the page. The first part of `fluent.css` is generic and reusable |
| `src-tauri/icons/` | the app's icon |

## License

Copyright (C) 2026 uirlisi

`Sciob` is free software under the [GNU General Public License](LICENSE), version 3 or, at your option, any later version. It comes without any warranty.

`yt-dlp`, `Deno` and `FFmpeg` are separate programs with their own licenses. They are downloaded from their own sources and aren't part of `Sciob`.

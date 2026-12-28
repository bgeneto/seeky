# The update of the OCR model in the real app

The script of step S4.2, for after the asset release is public. It uses a
program of its own, with its own data, so the installed Seeky and its index are
not touched. An agent can do all of it; it is written so that a person can, too.

## Before

1. The release `assets-stable-2026.12.28.1` is public
   ([publishing.md](publishing.md)), and the installed Seeky has the old OCR
   pack (`ocr/ppocrv6-tiny/…` in **Settings > Diagnostics**).
2. A folder `scans` with about ten pages that have no text: photos of pages or
   scanned PDF files, in Portuguese or English. Another scan stays outside it.
3. A build with a name of its own, from `plan/2026-12-27-sumoocr-default-manifest`,
   or from `main` once that is merged:

   ```powershell
   Set-Content "$env:TEMP\seeky-ocr.json" '{"identifier":"ai.seeky.ocrupdate"}'
   ```

   ```powershell
   cd apps\desktop; npm run tauri -- build --no-bundle --config "$env:TEMP\seeky-ocr.json"
   ```

   and one of the version before it, from the commit where the branch starts,
   in a second checkout with its own target folder.
4. The packs of the installed version, so that the old build downloads nothing:

   ```powershell
   Copy-Item -Recurse "$env:APPDATA\ai.seeky.desktop\assets" "$env:APPDATA\ai.seeky.ocrupdate\assets"
   ```

Never touch **Start with Windows** in this test: that switch is shared with the
installed program. The log is shared too: every build writes to
`%LOCALAPPDATA%\ai.seeky.desktop\logs`. To keep it apart, set `APPDATA` and
`LOCALAPPDATA` to another folder in the shell that starts the build. The data
stay in the real `%APPDATA%\ai.seeky.ocrupdate`.

## Steps

| # | Do | Must be true |
|---|---|---|
| 1 | Start the **old** build, switch on OCR for PDF files and pictures, add `scans`, and wait until it is indexed. Search a word that is on one scan and write down its place. Close the program from the tray | the scan is found |
| 2 | Start the **new** build | the window works at once; the word of step 1 finds the same scan with the same text, before and after the download |
| 3 | Wait. **Settings > Indexing** shows the update of the OCR pack while it is downloaded (4.3 MB). On a fast line that is over in a second or two | no click was needed, OCR was never off, and no other pack is downloaded |
| 4 | Look at the status bar and the log | no page is read again and no file is queued: the log has no OCR job after the update |
| 5 | Copy the other scan into `scans` | it is read and found; in **Settings > Diagnostics** the OCR model is SumoOCR tiny |
| 6 | Choose **WebGPU** in **Settings > Performance**, restart, and add one more scan | it is read on the card |
| 7 | Close the program and delete the folder `assets\ocr\ppocrv6-tiny` if it is still there. Start again | nothing is downloaded, and search works |
| 8 | Close the program, delete the folder `ai.seeky.ocrupdate` in `%APPDATA%` and in `%LOCALAPPDATA%`, and start the new build as a first installation with OCR | it downloads SumoOCR tiny and never PP-OCRv6 tiny |

## Already proved before the release

On 2026-12-28 an agent did these steps on Windows 11 with a build that took the
files from a server on the same computer instead of GitHub (a change of one
line that is in no commit). The pack of the installed version was there, and
nine scans with 27 pages of text.

| Step | Seen |
|---|---|
| 1 | 21 of 21 rare words found their page with the old model |
| 2, 3 | Seven files, 4.3 MB, only the pack of OCR, without a click. OCR was `ready` all the time |
| 4 | The rows of the read pages, passages, and vectors were the same byte for byte, and so were the answers and snippets of the 21 words. No job was added |
| 5 | Three new scans were read with SumoOCR tiny: 9 of 9 words. The old pages kept the text of the old model |
| 6 | After the change to WebGPU four more scans were read on the graphics card: 11 of 12 words; one was read without its last letters |
| 7 | Restarted twice: nothing was downloaded again. The old pack is deleted by itself; an empty folder stays |
| 8 | A first installation downloaded SumoOCR tiny and not PP-OCRv6 tiny: 30 of 30 words |
| Without a network | The old model stayed on and read two new scans; the log has one warning, `offline`. When the server was back, the update ran on request |

What this cannot prove: that the files are complete on GitHub, and the redirect
of GitHub to its file server. That is what S4.2 still has to show.

## After

Delete `ai.seeky.ocrupdate` in `%APPDATA%` and `%LOCALAPPDATA%`, and the second
checkout. Tick S4.2 in the [plan](plan.md) with what was seen.

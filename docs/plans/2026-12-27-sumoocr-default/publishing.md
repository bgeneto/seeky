# Publishing the files of the new OCR model

**Done on 2026-12-28**, with the maintainer's authorization. The commands stay
here as the example for the next asset release.

For the maintainer. The pull request with step S4.1 changes the manifest that
the program contains, so every file that it names has to be on the release
`assets-stable-2026.12.28.1` **before** that pull request is merged. Until then
a first installation of a build from `main` could download nothing.

Eight of the nine packs do not change. Their files are on the release
`assets-stable-2026.12.11.1` already, under their SHA-256, so only the OCR pack
is built (4.3 MB). The rest is about 540 MB to download and to upload again.

Needs: `gh` signed in with the right to write releases, Python 3.11, Rust, and
about 1.2 GB on the disk. Run everything in the root of a checkout of the branch
`plan/2026-12-27-sumoocr-default-manifest`, which is that pull request.

1. The files of the current release:

   ```powershell
   gh release download assets-stable-2026.12.11.1 --repo bgeneto/seeky --dir "$env:TEMP\seeky-assets\published"
   ```

2. The tool that builds the OCR pack:

   ```powershell
   py -V:Astral/CPython3.11.15 -m venv "$env:TEMP\seeky-assets\venv"
   ```

   (`py -0` lists the versions of Python on the computer; any 3.11 will do.)

   ```powershell
   & "$env:TEMP\seeky-assets\venv\Scripts\python.exe" -m pip install -r tools/model-export/requirements-stage.txt
   ```

3. All files of the new manifest, each one checked against its size and its
   SHA-256. It downloads the two graphs of SumoOCR tiny from Hugging Face at a
   fixed revision and converts them:

   ```powershell
   $env:PYTHONPATH = "tools/model-export/src"; & "$env:TEMP\seeky-assets\venv\Scripts\python.exe" -m seeky_model_export.stage_pack --manifest crates/seeky-provision/manifests/stable.json --recipes tools/model-export/recipes --reuse "$env:TEMP\seeky-assets\published" --out "$env:TEMP\seeky-assets\staged"
   ```

   Expected: nine lines. Eight end with `0 built`, and the line of
   `ocr/sumoocr-tiny/09471fb1-fp32` with `1 reused, 6 built`.

4. The upload to a **draft** release. The tool downloads every file again and
   checks it:

   ```powershell
   cargo run --release --locked -p seeky-publish --bin seeky-publish -- --repo bgeneto/seeky --manifest crates/seeky-provision/manifests/stable.json --source-dir "$env:TEMP\seeky-assets\staged" --store gh --manifest-out "$env:TEMP\seeky-assets\stable.json"
   ```

   Expected: `published 9 assets (36 files) to draft release assets-stable-2026.12.28.1`.
   (The manifest lists 46 files; those with the same content are uploaded once.)

5. The manifest that the tool wrote is the committed one. This prints nothing:

   ```powershell
   git diff --no-index --ignore-cr-at-eol crates/seeky-provision/manifests/stable.json "$env:TEMP\seeky-assets\stable.json"
   ```

6. Publish the draft. `--latest=false` keeps the app's release the latest one:

   ```powershell
   gh release edit assets-stable-2026.12.28.1 --repo bgeneto/seeky --draft=false --latest=false
   ```

7. Merge the pull request of step S4.1. Then step S4.2: see
   [update-check.md](update-check.md).

8. The temporary folder:

   ```powershell
   Remove-Item -Recurse -Force "$env:TEMP\seeky-assets"
   ```

**Do not delete** the release `assets-stable-2026.12.11.1`: the versions of
Seeky up to 0.7.9 download from it.

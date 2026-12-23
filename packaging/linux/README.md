# packaging/linux/

Files for the Linux packages, used by `scripts/make-linux-packages.sh` (run by `.github/workflows/installer.yml`).

| File | What it is |
|---|---|
| `musiton.desktop` | Start-menu entry for Musiton; opens `.musiton` files. |
| `musiraw.desktop` | Start-menu entry for MusiRaw. |
| `musiton.metainfo.xml` | AppStream description: software centres (Zorin's Software, KDE Discover) show the package as Musiton, not as MusiRaw. |
| `musiton-mime.xml` | The `.musiton` file type (shared-mime-info), so a double-click opens Musiton. |

The packages install the programs into `/opt/musiton/` (with `build.txt`, the build number, which Creative Hub reads) (Musiton, MusiRaw and `musiton-mcp` find each other there, and bundled plugins would go into `/opt/musiton/plugins/`) with links in `/usr/bin/`. The icon is `crates/musiton-app/assets/icon-256.png`.

"""Pack exactly the gateway's public asset map, using its normal assembler."""
from pathlib import Path
import json
import sys
root = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(root))
from bridge.api import html_preview, mermaid_render, visualize
from bridge.api.assets import FONT_ROUTE, PDF_CMAP_ROUTE, PDF_FONT_ROUTE, STATIC, served_asset_bytes

out = Path(sys.argv[1])
lines = []
for index, (url, (_, mime)) in enumerate(STATIC.items()):
    data = served_asset_bytes(root/'web', url)
    if url in ('/', '/index.html'):
        data = data.replace(b'<head>', b'<head><script src="/cmb-cloud-host.js"></script>', 1)
    name = f'cloud-web-{index}'
    (out/name).write_bytes(data)
    lines.append(f'{json.dumps(url)} => Some(({json.dumps(mime)}, include_bytes!("{name}"))),')
# Match the gateway's allowlist for math and PDF rendering. Do not expose the
# web source tree via the app loopback.
web = root/'web'
for directory, pattern in (('vendor/katex/fonts', FONT_ROUTE), ('vendor/pdfjs/cmaps', PDF_CMAP_ROUTE),
                           ('vendor/pdfjs/standard_fonts', PDF_FONT_ROUTE)):
    for file in sorted((web/directory).iterdir()):
        url = '/' + directory + '/' + file.name
        if not pattern.fullmatch(url) or file.is_symlink() or not file.is_file():
            continue
        mime = 'application/octet-stream' if file.suffix in {'.bcmap', '.pfb'} else 'font/' + file.suffix[1:]
        name = f'cloud-web-{len(lines)}'
        (out/name).write_bytes(file.read_bytes())
        lines.append(f'{json.dumps(url)} => Some(("{mime}", include_bytes!("{name}"))),')

# The three opaque renderers have distinct, restrictive CSPs. The normal
# document CSP cannot be inherited by these sandboxed child frames.
shells = []
for shell, body in ((html_preview, (web/html_preview.SHELL_FILE).read_bytes()),
                    (mermaid_render, mermaid_render.shell_bytes(web)), (visualize, visualize.shell_bytes(web))):
    name = f'cloud-web-shell-{len(shells)}'
    (out/name).write_bytes(body)
    shells.append(f'{json.dumps(shell.SHELL_PATH)} => Some(({json.dumps(shell.SHELL_CSP)}, include_bytes!("{name}"))),')
(out/'assets.rs').write_text('fn asset(path: &str) -> Option<(&\'static str, &\'static [u8])>{match path {\n'
                           + '\n'.join(lines) + '\n_=>None,}}\n'
                           + 'fn renderer(path: &str) -> Option<(&\'static str, &\'static [u8])>{match path {\n'
                           + '\n'.join(shells) + '\n_=>None,}}\n')

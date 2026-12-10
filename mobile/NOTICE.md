# Mobile companion preview

Copyright (c) 2026 try2love. Project code is covered by GNU AGPLv3, version 3 only (AGPL-3.0-only). See the repository LICENSE and NOTICE for the license and retained historical MIT notice.

Android QR scanning uses ZXing Core 3.5.3, Copyright ZXing authors, Apache License 2.0:
Full license: `licenses/ZXing-LICENSE.txt` (bundled in the APK as `assets/ZXing-LICENSE.txt`).
Upstream: https://github.com/zxing/zxing/blob/zxing-3.5.3/LICENSE

Android gateway menu icons use Lucide 0.468.0, converted to Android vector drawables.
Upstream: https://github.com/lucide-icons/lucide

ISC License

Copyright (c) for portions of Lucide are held by Cole Bemis 2013-2022 as part of Feather (MIT). All other copyright (c) for Lucide are held by Lucide Contributors 2022.

Permission to use, copy, modify, and/or distribute this software for any
purpose with or without fee is hereby granted, provided that the above
copyright notice and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF
MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR
ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN
ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF
OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.

The apps use the existing Codex Mobile Bridge web client. The native cloud protocol derives from Bridge Mobile by mc373906408 under its MIT license; the retained notice is in `shared/cloud/LICENSE.upstream` and its source reference is in `shared/cloud/UPSTREAM.md`. The upstream Flutter UI and chat adapters are not included.

Native cloud transport uses the shared `native/bridge-vnt` implementation and the application-only VNT core from vnt-dev/vnt-remote, pinned at `aaf23b965f07b89e1c6a6a5948ea271490f57126`. The VNT core retains Apache-2.0 in `native/bridge-vnt/vendor/vnt-core/LICENSE`, bundled as `VNT-Apache-2.0.txt`. Source provenance and local adaptations are recorded in `native/bridge-vnt/upstream.json`; the iOS and HarmonyOS source archives include that complete source tree and its lockfile. Bridge transport glue follows the repository license.

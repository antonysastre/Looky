The GPL doesn't prevent selling. It explicitly permits charging money. But there are two separate issues to understand, and only one of them is the GPL.

**1. The GPL side (manageable)**

The bundled ffmpeg is GPLv3 because it includes the libx264/libx265 encoders. Selling is fine; the obligations are about distribution:

- The GPL covers the **ffmpeg binary**, not automatically your whole app. Looky runs ffmpeg as a separate executable (a sidecar process, invoked via command line), not linked into your binary. The widely used interpretation is that this is "mere aggregation" — your app's own code stays under your license. Lots of commercial software ships ffmpeg exactly this way. It's not 100% settled law, but it's standard industry practice.
- For the ffmpeg binary itself you must: include the GPLv3 license text with the app, state that ffmpeg is included and GPL-licensed (an acknowledgements/about screen is typical), and make the **corresponding source code** available — strictly, the exact source for the binary you ship, so mirroring the source archive and build configuration yourself (or a written offer) is safer than just linking to ffmpeg.org.

So: sell the app, keep your code proprietary, comply for the ffmpeg binary. That's the whole GPL story.

**2. The codec patent side (separate, and independent of the GPL)**

H.264 and especially HEVC are patent-encumbered. The ffmpeg project doesn't and can't grant you patent licenses. For commercial distribution of software encoders:

- **H.264 (Via Licensing Alliance pool):** historically royalty-free below a threshold of 100,000 units/year, so small-scale sales are typically fine without paying anything — but you'd verify the current terms.
- **HEVC:** messier — multiple pools (Access Advance, Via, others), lower thresholds, more aggressive licensing. This is the riskier one if your stitcher re-encodes to HEVC.

**The clean commercial path**, if you want to avoid both issues: switch to an LGPL ffmpeg build (no libx264/x265) and use Apple's hardware encoders through it (`h264_videotoolbox`, `hevc_videotoolbox`). Apple has already licensed those codecs at the OS level, and LGPL compliance for a separate executable is trivial. The tradeoffs mentioned earlier apply — hardware encoders have less flexible quality control than CRF-based software encoding — but for a paid macOS app it's the usual choice.

Caveat: this is engineering-level understanding, not legal advice — if the app becomes a real commercial product, it's worth an hour with a software licensing lawyer.

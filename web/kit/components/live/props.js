// What a camera says about its pictures: the sizes and codecs of one channel, read from the
// parameter group Properties.Image. Every user may read that group, a viewer too (measured on
// AXIS OS 12.11).

/** Where the camera lists them. The answer is text, one `name=value` per line. */
export const PROPS_PATH = '/axis-cgi/param.cgi?action=list&group=Properties.Image';

const sizes = (text) => {
  const seen = new Set();
  const out = [];
  for (const s of (text || '').split(',').map((x) => x.trim())) {
    if (/^\d+x\d+$/.test(s) && !seen.has(s)) { seen.add(s); out.push(s); }
  }
  // Largest first, as the camera's own pages show them.
  const area = (s) => s.split('x').reduce((a, b) => a * b, 1);
  return out.sort((a, b) => area(b) - area(a));
};

/**
 * Reads the answer of PROPS_PATH for one channel (1 is the first view area).
 * Returns { codecs: ['h264', 'h265'], sizes: { h264: [...], h265: [...], jpeg: [...] } };
 * a list is empty when the camera said nothing about it.
 */
export function imageProps(text, channel = 1) {
  const p = {};
  for (const line of String(text || '').split(/\r?\n/)) {
    const at = line.indexOf('=');
    if (at > 0) p[line.slice(0, at).trim().replace(/^root\./, '')] = line.slice(at + 1).trim();
  }
  const view = `Properties.Image.I${Math.max(1, Number(channel) || 1) - 1}`;
  const formats = (p['Properties.Image.Format'] || '').toLowerCase().split(',').map((f) => f.trim());
  // A codec has its own list, else the view area's, else the camera's.
  const of = (codec) => sizes(p[`${view}.${codec}.Resolution`] || p[`${view}.Resolution`] || p['Properties.Image.Resolution']);
  return {
    codecs: ['h264', 'h265'].filter((c) => formats.includes(c)),
    sizes: { h264: of('H264'), h265: of('H265'), jpeg: of('JPEG') },
  };
}

/** A camera's answer for the gallery and for building a page without a camera. */
export const DEMO_PROPS = `root.Properties.Image.Format=jpeg,mjpeg,h264,h265
root.Properties.Image.Resolution=1920x1080,1280x720,640x360,320x180
root.Properties.Image.I0.H264.Resolution=1920x1080,1280x720,640x360,320x180
root.Properties.Image.I0.H265.Resolution=1920x1080,1280x720
root.Properties.Image.I0.JPEG.Resolution=1920x1080,1280x720,640x360,320x180`;

// Optional artwork export from the project root (Node + sharp). Cargo uses
// the checked-in PNG and ICO files, so building RustMeeter needs neither.
const fs = require("node:fs");
const sharp = require("sharp");
const logo = fs.readFileSync("assets/logo.svg", "utf8");
const defs = logo.match(/<defs>[\s\S]*?<\/defs>/)[0];

// Keep a full pixel between meter bars at the smallest Windows scales.
function tile(size) {
    const mark = size <= 20 ? `
      <g transform="scale(6.25)" fill="#60e7bf">
        <rect x="1" y="6" width="1" height="4" rx=".5"/>
        <rect x="3" y="4" width="2" height="8" rx="1"/>
        <path fill-rule="evenodd" d="M6 4Q6 3 7 3H10.5C15 3 15.5 8 12 9.5L14.6 13H12L9.5 9.8H8.3V13H6ZM8.3 5.1V7.8H10.4C12.4 7.8 12.4 5.1 10.4 5.1Z"/>
      </g>` : '<use xlink:href="#mark" x="11" y="18"/>';
    return `<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"
        width="1024" height="1024" viewBox="0 0 100 100">
        ${defs}
        <linearGradient id="base" x2=".35" y2="1">
            <stop stop-color="#213746"/><stop offset=".52" stop-color="#14212f"/><stop offset="1" stop-color="#0b1019"/>
        </linearGradient>
        <linearGradient id="edge" x2=".2" y2="1">
            <stop stop-color="#60838b"/><stop offset=".52" stop-color="#2a3c4b"/><stop offset="1" stop-color="#172635"/>
        </linearGradient>
        <rect x="1" y="1" width="98" height="98" rx="22" fill="url(#base)" stroke="url(#edge)" stroke-width="1.5"/>
        ${mark}
    </svg>`;
}

// An ICO directory followed by the corresponding 32-bit PNG images.
async function exportBrand() {
    // At 150% scaling both header sizes downsample the 56 px mipmap.
    await sharp(Buffer.from(logo), { density: 252 }).png().toFile("assets/logo.png");
    const sizes = [16, 20, 24, 28, 32, 40, 48, 64, 96, 128, 256];
    const directory = Buffer.alloc(6 + 16 * sizes.length);
    directory.writeUInt16LE(1, 2);
    directory.writeUInt16LE(sizes.length, 4);
    const images = [];
    let offset = directory.length;
    for (const [i, size] of sizes.entries()) {
        const png = await sharp(Buffer.from(tile(size))).resize(size).png().toBuffer();
        if (size === 64) fs.writeFileSync("assets/RustMeeter.png", png);
        const entry = 6 + 16 * i;
        directory[entry] = directory[entry + 1] = size % 256;
        directory.writeUInt16LE(1, entry + 4);
        directory.writeUInt16LE(32, entry + 6);
        directory.writeUInt32LE(png.length, entry + 8);
        directory.writeUInt32LE(offset, entry + 12);
        images.push(png);
        offset += png.length;
    }
    fs.writeFileSync("assets/RustMeeter.ico", Buffer.concat([directory, ...images]));
}
exportBrand();

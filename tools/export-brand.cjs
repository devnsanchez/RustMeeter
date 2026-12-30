// Optional artwork export. Cargo uses the checked-in PNG and ICO files.
// npm install --prefix target/brand-tools --no-save --no-package-lock --ignore-scripts @resvg/resvg-js@2.6.2
// node tools/export-brand.cjs --check   (compare a fresh export in target/)
// node tools/export-brand.cjs           (update assets after editing the SVGs)
const fs = require("node:fs");
const { join } = require("node:path");
const { createRequire } = require("node:module");

const args = process.argv.slice(2);
if (args.length > 1 || (args.length && args[0] !== "--check")) {
    throw new Error("Usage: node tools/export-brand.cjs [--check]");
}
const check = args[0] === "--check";
const assets = join(__dirname, "..", "assets");
const target = join(__dirname, "..", "target");
const tools = createRequire(join(target, "brand-tools", "package.json"));
const { Resvg } = tools("@resvg/resvg-js");
const sizes = [16, 20, 24, 28, 32, 40, 48, 64, 96, 128, 256];

function render(svg, width) {
    return new Resvg(svg, {
        fitTo: { mode: "width", value: width },
        font: { loadSystemFonts: false },
    }).render().asPng();
}

// ICONDIR followed by one directory entry per 32-bit PNG.
function windowsIcon(frames) {
    const directory = Buffer.alloc(6 + 16 * frames.size);
    directory.writeUInt16LE(1, 2);
    directory.writeUInt16LE(frames.size, 4);
    let offset = directory.length;
    let entry = 6;
    for (const [size, png] of frames) {
        directory[entry] = directory[entry + 1] = size % 256;
        directory.writeUInt16LE(1, entry + 4);
        directory.writeUInt16LE(32, entry + 6);
        directory.writeUInt32LE(png.length, entry + 8);
        directory.writeUInt32LE(offset, entry + 12);
        offset += png.length;
        entry += 16;
    }
    return Buffer.concat([directory, ...frames.values()]);
}

const symbol = fs.readFileSync(join(assets, "symbole.svg"));
const logo = fs.readFileSync(join(assets, "logo.svg"));
const frames = new Map(sizes.map(size => [size, render(symbol, size)]));
const files = {
    "RustMeeter.ico": windowsIcon(frames),
    "RustMeeter.png": frames.get(64),
    "logo.png": render(logo, 1393), // 398 × 64 at 3.5× for the header mipmaps.
};

let output = assets;
if (check) {
    fs.mkdirSync(target, { recursive: true });
    output = fs.mkdtempSync(join(target, "brand-check-"));
}
for (const [name, data] of Object.entries(files)) {
    fs.writeFileSync(join(output, name), data);
}
if (check) {
    for (const name of Object.keys(files)) {
        const exported = fs.readFileSync(join(output, name));
        if (!exported.equals(fs.readFileSync(join(assets, name)))) {
            throw new Error(`${name} differs from the checked-in asset`);
        }
    }
    console.log(`Matched ${frames.size} ICO frames, tray PNG and header PNG in ${output}`);
}

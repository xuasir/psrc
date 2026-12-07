import { execFileSync } from 'node:child_process'
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { makeOpaquePng } from './opaque-png.mjs'

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const icons = join(root, 'src-tauri/icons')
const appIcons = join(root, 'iosapp/PSRC/Resources/Assets.xcassets/AppIcon.appiconset')
const brandAssets = join(root, 'iosapp/PSRC/Resources/Assets.xcassets/PSRCBrand.imageset')
const temporary = mkdtempSync(join(tmpdir(), 'psrc-icons-'))
const source = readFileSync(join(icons, 'icon-source.svg'), 'utf8')
const background = /<g id="icon-background">[\s\S]*?<\/g>/
const cli = join(root, 'node_modules/@tauri-apps/cli/tauri.js')

function generate(input, output, sizes = []) {
  execFileSync(process.execPath, [
    cli, 'icon', input, '--output', output,
    ...sizes.flatMap(size => ['--png', String(size)]),
  ], { cwd: root, stdio: 'pipe' })
}

try {
  // Tauri 的跨平台生成器统一输出；临时移动端尺寸由 finally 清理。
  const desktop = join(temporary, 'desktop')
  generate(join(icons, 'icon-source.svg'), desktop)
  for (const name of ['32x32.png', '128x128.png', '128x128@2x.png', 'icon.png', 'icon.ico', 'icon.icns']) {
    copyFileSync(join(desktop, name), join(icons, name))
  }
  generate(join(icons, 'icon-source.svg'), join(temporary, 'preview'), [1024])
  copyFileSync(join(temporary, 'preview/1024x1024.png'), join(icons, 'icon-source-1024.png'))

  mkdirSync(join(root, 'src/assets/brand'), { recursive: true })
  mkdirSync(join(root, 'public'), { recursive: true })
  const brandSource = source
    .replace(background, '')
    .replace('viewBox="0 0 1024 1024"', 'viewBox="160 160 704 704"')
  writeFileSync(join(root, 'src/assets/brand/psrc-mark.svg'), brandSource)
  writeFileSync(join(root, 'public/favicon.svg'), source)

  // 页面标志复用唯一源稿；浅色使用蓝宝石前景，深色保留冷白渐变。
  mkdirSync(brandAssets, { recursive: true })
  const brandImages = []
  for (const appearance of ['light', 'dark']) {
    const svg = appearance === 'dark' ? brandSource : brandSource.replace(
      /<linearGradient id="glass"[\s\S]*?<\/linearGradient>/,
      '<linearGradient id="glass" x1="300" y1="190" x2="760" y2="830" gradientUnits="userSpaceOnUse"><stop stop-color="#00439C"/><stop offset="1" stop-color="#0070D1"/></linearGradient>',
    )
    const input = join(temporary, `brand-${appearance}.svg`)
    const output = join(temporary, `brand-${appearance}`)
    const filename = `psrc-brand-${appearance}.png`
    writeFileSync(input, svg)
    generate(input, output, [256])
    copyFileSync(join(output, '256x256.png'), join(brandAssets, filename))
    brandImages.push({
      ...(appearance === 'light' ? {} : { appearances: [{ appearance: 'luminosity', value: 'dark' }] }),
      filename, idiom: 'universal', scale: '1x',
    })
  }
  writeFileSync(join(brandAssets, 'Contents.json'), `${JSON.stringify({ images: brandImages, info: { author: 'xcode', version: 1 } }, null, 2)}\n`)

  const images = []
  for (const appearance of ['default', 'dark', 'tinted']) {
    let svg = source.replace(background,
      `<g id="icon-background"><rect width="1024" height="1024" fill="url(#ios-${appearance === 'default' ? 'blue' : appearance})"/></g>`)
      .replace('<g id="brand-mark"', '<g id="brand-mark" transform="translate(-61.44 -61.44) scale(1.12)"')
    // iOS 着色图使用灰阶前景与全幅不透明底板，由系统统一裁切圆角。
    if (appearance === 'tinted') {
      svg = svg.replaceAll('fill="url(#glass)"', 'fill="#FFFFFF"')
        .replaceAll('stroke="url(#glass)"', 'stroke="#FFFFFF"')
        .replaceAll('fill="#003087"', 'fill="#000000"')
        .replaceAll('stroke="#003087"', 'stroke="#000000"')
    }
    const input = join(temporary, `${appearance}.svg`)
    const output = join(temporary, appearance)
    const filename = `psrc-${appearance}-1024.png`
    writeFileSync(input, svg)
    generate(input, output, [1024])
    copyFileSync(join(output, '1024x1024.png'), join(appIcons, filename))
    makeOpaquePng(join(appIcons, filename))
    images.push({
      ...(appearance === 'default' ? {} : { appearances: [{ appearance: 'luminosity', value: appearance }] }),
      filename, idiom: 'universal', platform: 'ios', size: '1024x1024',
    })
  }
  writeFileSync(join(appIcons, 'Contents.json'), `${JSON.stringify({ images, info: { author: 'xcode', version: 1 } }, null, 2)}\n`)
  console.log('已生成 PSRC 桌面、网页与 iOS 图标。')
} finally {
  rmSync(temporary, { recursive: true, force: true })
}

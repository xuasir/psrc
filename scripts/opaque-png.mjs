import { readFileSync, writeFileSync } from 'node:fs'
import { deflateSync, inflateSync } from 'node:zlib'

const crcTable = Array.from({ length: 256 }, (_, value) => {
  for (let bit = 0; bit < 8; bit++) value = (value >>> 1) ^ ((value & 1) ? 0xEDB88320 : 0)
  return value >>> 0
})

function chunk(type, data) {
  const result = Buffer.alloc(data.length + 12)
  result.writeUInt32BE(data.length)
  result.write(type, 4, 'ascii')
  data.copy(result, 8)
  let crc = 0xFFFFFFFF
  for (const byte of result.subarray(4, -4)) crc = (crc >>> 8) ^ crcTable[(crc ^ byte) & 255]
  result.writeUInt32BE((crc ^ 0xFFFFFFFF) >>> 0, result.length - 4)
  return result
}

function paeth(left, up, diagonal) {
  const value = left + up - diagonal
  const a = Math.abs(value - left), b = Math.abs(value - up), c = Math.abs(value - diagonal)
  return a <= b && a <= c ? left : b <= c ? up : diagonal
}

// 仅处理 Tauri 生成器的 8-bit RGBA PNG；iOS 图标导出为 RGB，保持像素原值。
export function makeOpaquePng(path) {
  const png = readFileSync(path)
  const header = Buffer.from(png.subarray(16, 29))
  if (!png.subarray(0, 8).equals(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10])) ||
      !header.subarray(8).equals(Buffer.from([8, 6, 0, 0, 0]))) {
    throw new Error(`图标格式需要为非交错 8-bit RGBA PNG：${path}`)
  }
  const width = header.readUInt32BE(0), height = header.readUInt32BE(4)
  const data = []
  for (let offset = 8; offset < png.length;) {
    const length = png.readUInt32BE(offset)
    if (png.toString('ascii', offset + 4, offset + 8) === 'IDAT') data.push(png.subarray(offset + 8, offset + 8 + length))
    offset += length + 12
  }
  const raw = inflateSync(Buffer.concat(data))
  const stride = width * 4, rgbStride = width * 3 + 1
  if (raw.length !== (stride + 1) * height) throw new Error(`PNG 像素长度异常：${path}`)
  const rgb = Buffer.alloc(rgbStride * height)
  let previous = Buffer.alloc(stride)
  for (let y = 0; y < height; y++) {
    const offset = y * (stride + 1), filter = raw[offset]
    if (filter > 4) throw new Error(`PNG 滤波类型异常：${path}`)
    const row = Buffer.from(raw.subarray(offset + 1, offset + 1 + stride))
    for (let x = 0; x < stride; x++) {
      const left = row[x - 4] ?? 0, up = previous[x], diagonal = previous[x - 4] ?? 0
      const predictor = [0, left, up, (left + up) >>> 1, paeth(left, up, diagonal)][filter]
      row[x] = (row[x] + predictor) & 255
    }
    for (let x = 0; x < width; x++) {
      if (row[x * 4 + 3] !== 255) throw new Error(`iOS 图标存在透明像素：${path}`)
      row.copy(rgb, y * rgbStride + 1 + x * 3, x * 4, x * 4 + 3)
    }
    previous = row
  }
  header[9] = 2
  writeFileSync(path, Buffer.concat([png.subarray(0, 8), chunk('IHDR', header), chunk('IDAT', deflateSync(rgb)), chunk('IEND', Buffer.alloc(0))]))
}

// Small deterministic ZIP_STORED writer. No compression, ZIP64 or path traversal.
import { ComputeError } from './protocol.js';

const CRC_TABLE = Uint32Array.from({ length: 256 }, (_, value) => {
  for (let bit = 0; bit < 8; bit++) value = value & 1 ? 0xedb88320 ^ (value >>> 1) : value >>> 1;
  return value >>> 0;
});
function crc32(bytes) {
  let value = 0xffffffff;
  for (const byte of bytes) value = CRC_TABLE[(value ^ byte) & 255] ^ (value >>> 8);
  return (value ^ 0xffffffff) >>> 0;
}

export function storedZip(entries, { maxBytes = 32 * 1024 * 1024 } = {}) {
  if (!Array.isArray(entries) || !entries.length || entries.length > 128
      || !Number.isSafeInteger(maxBytes) || maxBytes < 1 || maxBytes > 64 * 1024 * 1024) {
    throw new ComputeError('Invalid bounded export archive limits', 'EXPORT_BUNDLE_TOO_LARGE');
  }
  const names = new Set();
  const records = entries.map(({ name, bytes }) => {
    if (typeof name !== 'string' || !/^[a-zA-Z0-9][a-zA-Z0-9._-]{0,127}$/.test(name) || names.has(name)
        || !(bytes instanceof Uint8Array) || !(bytes.buffer instanceof ArrayBuffer)) {
      throw new ComputeError('Invalid unique export archive entry', 'INVALID_EXPORT_BUNDLE');
    }
    names.add(name);
    return { name, encoded: new TextEncoder().encode(name), bytes, crc: 0, offset: 0 };
  });
  const localBytes = records.reduce((sum, entry) => sum + 30 + entry.encoded.length + entry.bytes.length, 0);
  const directoryBytes = records.reduce((sum, entry) => sum + 46 + entry.encoded.length, 0);
  const total = localBytes + directoryBytes + 22;
  if (total > maxBytes) throw new ComputeError('The checked-run archive exceeds its byte budget', 'EXPORT_BUNDLE_TOO_LARGE');
  for (const record of records) record.crc = crc32(record.bytes);
  const output = new Uint8Array(total), data = new DataView(output.buffer);
  let at = 0;
  const u16 = (value) => { data.setUint16(at, value, true); at += 2; };
  const u32 = (value) => { data.setUint32(at, value, true); at += 4; };
  const copy = (bytes) => { output.set(bytes, at); at += bytes.length; };
  for (const entry of records) {
    entry.offset = at;
    u32(0x04034b50); u16(20); u16(0x0800); u16(0); u16(0); u16(0x21);
    u32(entry.crc); u32(entry.bytes.length); u32(entry.bytes.length); u16(entry.encoded.length); u16(0);
    copy(entry.encoded); copy(entry.bytes);
  }
  for (const entry of records) {
    u32(0x02014b50); u16(20); u16(20); u16(0x0800); u16(0); u16(0); u16(0x21);
    u32(entry.crc); u32(entry.bytes.length); u32(entry.bytes.length); u16(entry.encoded.length);
    u16(0); u16(0); u16(0); u16(0); u32(0); u32(entry.offset);
    copy(entry.encoded);
  }
  u32(0x06054b50); u16(0); u16(0); u16(records.length); u16(records.length);
  u32(directoryBytes); u32(localBytes); u16(0);
  return output;
}

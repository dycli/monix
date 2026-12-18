// Zero-knowledge client-side WebCrypto vault encryption for iq.su.is.
// The passphrase and AES-256-GCM vaultKey NEVER leave browser memory.
// Only a derived vaultId, an independent authToken (scrypt-hashed server-side),
// and authenticated AES-GCM ciphertext touch the server or disk.

const PBKDF2_ITERS = 310000;
const DOMAIN_SALT = new TextEncoder().encode("iq.su.is:zero-knowledge-vault:v1");

function toHex(buf) {
  return Array.from(new Uint8Array(buf), b => b.toString(16).padStart(2, "0")).join("");
}

function toB64(buf) {
  const bytes = new Uint8Array(buf);
  let bin = "";
  for (let i = 0; i < bytes.length; i++) bin += String.fromCharCode(bytes[i]);
  return btoa(bin);
}

function fromB64(str) {
  const bin = atob(str);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

async function sha256(bytes) {
  return crypto.subtle.digest("SHA-256", bytes);
}

export async function deriveVaultCredentials(passphrase) {
  if (!passphrase || passphrase.length < 6) {
    throw new Error("Passphrase must be at least 6 characters.");
  }
  const enc = new TextEncoder();
  const baseKey = await crypto.subtle.importKey(
    "raw",
    enc.encode(passphrase),
    "PBKDF2",
    false,
    ["deriveBits"]
  );
  // Derive 512 bits: first 256 bits -> AES-256-GCM vaultKey (never leaves client);
  // second 256 bits -> authSeed -> vaultId + authToken (server auth only).
  const rawBits = await crypto.subtle.deriveBits(
    { name: "PBKDF2", salt: DOMAIN_SALT, iterations: PBKDF2_ITERS, hash: "SHA-256" },
    baseKey,
    512
  );
  const rawBytes = new Uint8Array(rawBits);
  const encKeyBytes = rawBytes.slice(0, 32);
  const authSeedBytes = rawBytes.slice(32, 64);

  const vaultKey = await crypto.subtle.importKey(
    "raw",
    encKeyBytes,
    { name: "AES-GCM", length: 256 },
    false,
    ["encrypt", "decrypt"]
  );

  // Domain-separated vaultId and authToken from authSeedBytes (completely independent of encKeyBytes)
  const idInput = new Uint8Array(authSeedBytes.length + 3);
  idInput.set(enc.encode("id:"), 0);
  idInput.set(authSeedBytes, 3);
  const vaultId = toHex(await sha256(idInput)).slice(0, 32);

  const authInput = new Uint8Array(authSeedBytes.length + 5);
  authInput.set(enc.encode("auth:"), 0);
  authInput.set(authSeedBytes, 5);
  const authToken = toB64(await sha256(authInput));

  // Wipe transient raw slices
  encKeyBytes.fill(0);
  authSeedBytes.fill(0);
  rawBytes.fill(0);

  return { vaultId, authToken, vaultKey };
}

export async function encryptVaultObject(vaultKey, obj) {
  const iv = crypto.getRandomValues(new Uint8Array(12));
  const plaintext = new TextEncoder().encode(JSON.stringify(obj));
  const ct = await crypto.subtle.encrypt(
    { name: "AES-GCM", iv },
    vaultKey,
    plaintext
  );
  return JSON.stringify({
    v: 1,
    iv: toB64(iv),
    ct: toB64(ct),
  });
}

export async function decryptVaultObject(vaultKey, payloadStr) {
  const parsed = JSON.parse(payloadStr);
  if (!parsed || parsed.v !== 1 || !parsed.iv || !parsed.ct) {
    throw new Error("Unsupported vault ciphertext envelope.");
  }
  const iv = fromB64(parsed.iv);
  const ct = fromB64(parsed.ct);
  const plainBuf = await crypto.subtle.decrypt(
    { name: "AES-GCM", iv },
    vaultKey,
    ct
  );
  return JSON.parse(new TextDecoder().decode(plainBuf));
}

export function readBlobDataUrl(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    // A dropped file can become unavailable while the desktop is handing it off.
    const timeout = setTimeout(() => {
      reject(new Error('File read timed out.'))
      reader.abort()
    }, 30_000)
    reader.onloadend = () => clearTimeout(timeout)
    reader.onload = () => resolve(String(reader.result))
    reader.onerror = () => reject(reader.error)
    reader.onabort = () => reject(new Error('File read interrupted.'))
    try {
      reader.readAsDataURL(blob)
    } catch (error) {
      clearTimeout(timeout)
      reject(error)
    }
  })
}

export async function blobToBase64(blob: Blob): Promise<string> {
  const dataUrl = await readBlobDataUrl(blob)
  return dataUrl.slice(dataUrl.indexOf(',') + 1)
}

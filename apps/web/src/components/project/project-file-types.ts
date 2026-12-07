export function isProjectImage(path: string) {
  return /\.(png|jpe?g|gif|webp|bmp|svg|avif|ico)$/i.test(path)
}

export function isProjectPdf(path: string) {
  return /\.pdf$/i.test(path)
}

export function isProjectMarkdown(path: string) {
  return /\.(md|markdown|mdx)$/i.test(path)
}

/** Files the gateway hands out as a data URL instead of UTF-8 text. */
export function isProjectBinaryPreview(path: string) {
  return isProjectImage(path) || isProjectPdf(path)
}

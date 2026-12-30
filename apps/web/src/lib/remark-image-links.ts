import type { Image, ImageReference, Parent, Root } from 'mdast'

// A preview (or a remote-image consent button) cannot be nested inside a link.
// Keep the original destination and any formatted link text beside the images.
export function remarkImageLinks() {
  return (tree: Root, file: { value: unknown }) => {
    if (!String(file.value).includes('![')) return

    function visit(parent: Parent, images?: (Image | ImageReference)[]) {
      for (let i = 0; i < parent.children.length; i++) {
        const node = parent.children[i]
        if (images && (node.type === 'image' || node.type === 'imageReference')) {
          images.push(node)
          parent.children.splice(i--, 1)
        } else if (node.type === 'link' || node.type === 'linkReference') {
          const previews: (Image | ImageReference)[] = []
          visit(node, previews)
          if (!previews.length) continue
          if (!node.children.some(child => child.type !== 'text' || child.value.trim())) {
            node.children = [{ type: 'text', value: 'Open link' }]
          }
          parent.children.splice(i, 0, ...previews)
          i += previews.length
        } else if ('children' in node) {
          visit(node, images)
          if (images && !node.children.length) parent.children.splice(i--, 1)
        }
      }
    }
    visit(tree)
  }
}

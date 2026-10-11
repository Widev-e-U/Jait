import { ImageViewerContent } from './image-viewer'
import { Dialog, DialogTrigger } from '@/components/ui/dialog'
import type { UserImageAttachment } from '@/lib/user-message-segments'

function imageSource(image: UserImageAttachment): string {
  return image.data.startsWith('data:') ? image.data : `data:${image.mimeType};base64,${image.data}`
}

export function UserMessageImages({ images }: { images: UserImageAttachment[] }) {
  if (!images.length) return null
  return <div className="mb-2 flex min-w-0 flex-wrap gap-2" data-user-message-images data-no-message-edit onClick={event => event.stopPropagation()}>
    {images.map((image, index) => <Dialog key={`${image.name}-${index}`}>
      <DialogTrigger asChild>
        <button type="button" className="relative overflow-hidden rounded-lg border border-border bg-muted p-1 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring" aria-label={`Expand image ${image.name}`} data-image-number={index + 1}>
          <img src={imageSource(image)} alt={image.name} className="h-28 max-w-[min(220px,65vw)] object-contain" />
          <span className="absolute bottom-1 left-1 rounded bg-background/90 px-1.5 py-0.5 text-xs font-medium tabular-nums">[{index + 1}]</span>
        </button>
      </DialogTrigger>
      <ImageViewerContent src={imageSource(image)} alt={image.name} />
    </Dialog>)}
  </div>
}

export function UserMessageImageReference({ image, number }: { image: UserImageAttachment; number: number }) {
  return <Dialog>
    <DialogTrigger asChild>
      <button type="button" className="mx-0.5 inline-flex rounded border border-border/70 bg-background/50 px-1.5 text-xs font-medium tabular-nums align-middle hover:bg-background focus-visible:ring-2 focus-visible:ring-ring" aria-label={`View image ${number}: ${image.name}`} data-image-reference={number} data-no-message-edit onClick={event => event.stopPropagation()}>[{number}]</button>
    </DialogTrigger>
    <ImageViewerContent src={imageSource(image)} alt={image.name} />
  </Dialog>
}

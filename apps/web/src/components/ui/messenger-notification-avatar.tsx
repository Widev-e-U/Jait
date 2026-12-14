import { MessageCircle } from 'lucide-react'
import { Avatar, AvatarFallback, AvatarImage } from './avatar'

export function MessengerNotificationAvatar({ src }: { src?: string }) {
  return (
    <Avatar aria-hidden="true" className="h-8 w-8">
      <AvatarImage src={src} alt="" className="object-cover" />
      <AvatarFallback className="text-muted-foreground">
        <MessageCircle className="size-icon-sm" />
      </AvatarFallback>
    </Avatar>
  )
}

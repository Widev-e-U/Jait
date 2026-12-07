export function scrollBehavior(behavior: ScrollBehavior = 'smooth'): ScrollBehavior {
  return behavior === 'smooth' && window.matchMedia('(prefers-reduced-motion: reduce)').matches
    ? 'instant'
    : behavior
}

# Jait UI standard

Use this standard when building or reviewing Jait’s web UI, including the shared UI in desktop and mobile wrappers. Jait is a workspace for talking to agents, seeing what they do, and taking control when needed. Make the current work, its state, and the next available action easy to find. Keep navigation compact so conversations, forms, and results have room to breathe.

## Use the existing system

- Use the live navigation sidebar, chat list and panel, chat composer, and Settings header menu as the visual references across Jait. Carry their compact spacing, quiet dividers, flat surfaces, restrained color, and clear selected state into other pages and shared controls.
- Define shared visual scales in [Tailwind](../apps/web/tailwind.config.js) and theme colors and surfaces in [index.css](../apps/web/src/index.css). Start with a [shared UI primitive](../apps/web/src/components/ui) for buttons, inputs, selects, tooltips, menus, and dialogs. Read a neighboring surface before introducing a new pattern.
- Use the shared shadcn `SelectField` or `Select` for dropdowns. Use a searchable `Popover` with keyboard navigation for long lists and editable suggestions. Avoid browser-native select and datalist menus throughout Jait.
- Match by role across screens. A provider mark, page title, timestamp, and primary action each get a consistent treatment wherever they appear. Each may use a different treatment from the other roles.
- Apply the defaults to new and touched UI. When a shared primitive produces the same defect on several screens, fix it there and verify representative callers. Add a token when a recurring role needs one and the existing scale cannot express it. Document where to use it here. Give deliberate exceptions a reason, such as a graph label or a branded mark.

## Icons and targets

The icon drawing and its interactive target have separate sizes.

| Role | Glyph size | Use |
| --- | --- | --- |
| Inline indicator | 12 px · `size-icon-xs` | Chevron, sort indicator, or small adornment next to text |
| Compact indicator | 14 px · `size-icon-sm` | Status glyph in a dense row or a small contextual affordance |
| Standard control or identity | 16 px · `size-icon-md` | Toolbar and row actions, navigation icons, provider marks |
| Standalone emphasis | 20 or 24 px · `size-5` or `size-6` | A focal point such as an empty state or prominent standalone control |

- Use the same 16 px provider mark in the chat list, composer, and provider picker at desktop and mobile widths. Preserve the mark’s aspect ratio and use the exact account label where identity matters, for example `Codex: Work`. The chat-row tooltip can add model and effort.
- Use Lucide for UI actions. Align icons to their labels optically, use consistent stroke weight in the same control family, and use `currentColor` where the glyph follows the control state. Preserve provider and product artwork. Hide decorative icons from assistive technology and name the action on the control itself.
- Use the selected provider’s logo for actions that run through that provider. Use an icon that represents the action when no provider is selected. Never use robot icons in the Jait interface.
- Use a 44 × 44 px target for standalone controls on touch or other coarse pointers, including icon-only navigation, dismiss, and overflow actions. Compact desktop controls normally use a 32 or 36 px target. Keep the WCAG 2.2 AA target-size floor of 24 × 24 CSS px or satisfy a documented criterion exception. Keep hit regions from overlapping. [WCAG 2.2 target size](https://www.w3.org/TR/WCAG22/#target-size-minimum)

## Typography

| Role | Default | Treatment |
| --- | --- | --- |
| Page title | 14 px in workspace chrome, 20–24 px for standalone content | `ui-workspace-heading` in a toolbar, `workspace-title` or `page-title` in content |
| Section or detail title | 16 px | `section-title` |
| UI body, forms, and standard controls | 14 px | `text-sm`, regular body, medium controls |
| Transcript prose and multiline input | 16 px | `text-base`, regular, approximately 1.5–1.6 line height for prose |
| Compact label and metadata | 12 px | `text-compact-label` for chat titles and dense chrome, `text-xs` for supporting metadata outside it |

- Use the app font for UI and reserve monospace for code, commands, paths, and machine identifiers. Use tabular numerals where counts or timers change in place. Keep 10–11 px text for incidental, redundant data in legacy dense views when migrating them. Put readable labels and actionable information at 12 px or larger.
- Chat titles and the desktop composer’s provider label share `text-compact-label`. Use weight and color for unread state and hierarchy. Preserve the mobile composer’s 14 px control labels. Use 16 px for editable text on mobile to avoid Safari’s focus zoom.
- Let labels wrap where space allows. For essential names that must truncate, provide the full text through a detail view or keyboard-accessible tooltip. Use the [shared tooltip](../apps/web/src/components/ui/tooltip.tsx) for supplemental text. Size long-form prose to roughly 60–80 characters per line where the pane permits it.

## Layout and components

- Use a shared edge for a page’s title, toolbar, and content. Group with spacing, then add dividers at real boundaries. Use 4–8 px within a control, 8–12 px between items in a group, 16 px for a compact pane inset, and 24 px for section gaps and roomy page insets. Prefer existing Tailwind steps.
- Use one prominent action per task region. Keep its placement stable while loading, filtering, or resizing. Use clear text for primary, destructive, and unfamiliar actions. Use `Button` variants for hierarchy and preserve visible emphasis when the control becomes compact.
- Sidebar and list panels follow the chat panel, through the `SidePanel` shell and `SidePanelRow` rows in [side-panel.tsx](../apps/web/src/components/ui/side-panel.tsx) (and `sidePanelRowClassName` for complex rows that need drag handles, menus, or previews): a 35 px header on fine pointers with 44 px controls on touch, over a scrolling list padded `px-1.5 py-1.5`; rows are `gap-1.5 rounded-md px-1.5 py-1.5` with a `size-icon-sm` identity icon, a truncated `text-compact-label`, inline muted meta (`text-2xs`) on the same line, hover/focus-revealed actions (always shown on touch and on the selected row), `bg-primary/15` when selected, and `hover:bg-muted/40` otherwise. Panels following this treatment: the chat/project lists, repositories, team chats, Messenger conversations, email folders and message list, pull requests, the project Files/Source Control trees, and the diff file list. A preview may sit under the label in muted `text-2xs`, as chat rows do; other per-item detail, such as a repository's location or available providers, stays in the item's menu or detail view. Do not use full-bleed row dividers or `bg-accent`/`bg-secondary` selected fills in these panels — menus and popovers keep the `bg-accent` item treatment, a different role.
- Use `ui-panel-toolbar` and the `panel` and `panel-icon` button sizes for compact panel headers and tab bars. Use `ui-workspace-header` and `ui-workspace-heading` for page and detail toolbars. Keep titles and actions close to the work and align them with the content edge. Let controls wrap when necessary. Use the same `bg-primary/15` selection and `hover:bg-muted/40` feedback for lists and view switches. Use the `selected` button variant for a view switch that already exposes its pressed state.
- Use the Settings header menu for page sections. Shared `TabsList` and `TabsTrigger` provide its muted rounded strip, compact labels, and raised active tab. Keep the strip horizontally scrollable when the labels cannot fit the pane.
- Take form and grouped-control surfaces from the composer. `ui-inset-surface` uses its light and dark fills and pairs with a single border. Shared fields and cards use a flat finish. Reserve prominent shadows for overlays and other floating UI, and keep a visible keyboard focus ring on controls.
- Lists with columns and spatial views such as calendars, graphs, terminals, and diffs keep the layouts their content needs. Apply the same chrome, color, and control patterns around those layouts.
- Treat list and detail as one workspace. Align row identity, metadata, state, and actions across siblings. Preserve selection and scroll when transferring between panes. On narrow screens, show one pane at a time when two no longer fit, with a named way back. Calendar grids, diffs, graphs, and terminals may keep spatial layouts or local scroll when their content requires it.
- Keep labels and actions usable through long content, a soft keyboard, and safe-area insets. Scroll the content of a tall dialog and keep actions reachable. Use `min-w-0` for shrinkable columns and check behavior in a narrow pane on a wide screen too.

## Color, state, and feedback

- Use semantic surface and foreground pairs from the theme, including `background`/`foreground`, `muted`/`muted-foreground`, and `popover`/`popover-foreground`. Use `primary` for important actions and `destructive` for destructive intent. Keep brand colors and visualization palettes scoped to those roles. Reuse border and radius defaults. Use elevation for floating surfaces.
- In token usage charts, use `primary` for reported tokens and `chart-estimated` for estimates. Keep both series labeled and provide exact counts in a table.
- Check the actual colors after opacity and backgrounds are composited in both themes. Aim for WCAG 2.2 AA, including 4.5:1 for normal text and 3:1 for large text and the visual information needed to identify controls and their states. Pair status colors with a label or recognizable glyph and an accessible name. [WCAG 2.2 text contrast](https://www.w3.org/TR/WCAG22/#contrast-minimum) · [Non-text contrast](https://www.w3.org/TR/WCAG22/#non-text-contrast)
- Keep selected, unread, keyboard-focused, pending, disabled, failed, and successful states distinguishable wherever they apply. Expose active state programmatically and reserve `aria-live` or status announcements for meaningful changes. For streaming output, announce progress or completion at sensible boundaries.
- A loading state says what is pending and preserves the surrounding layout. An empty state explains what is missing and offers an available next action. An error states what failed and how to recover, close to the affected item. Preserve user input when retry is available. For chat and tools, disclose the scope of approvals and keep running, waiting for approval, waiting for an answer, and failed distinguishable.

## Interaction, motion, and copy

- Prefer native buttons, links, and inputs. Give controls names, preserve visible focus, and make the full task usable by keyboard. Dialogs trap focus while open and return it to the trigger or a meaningful successor. Offer an alternative for drag-only tasks and keep key actions available on touch without hover.
- Use `--motion-feedback` (120 ms) for small feedback and tooltip fades, `--motion-overlay` (180 ms) for simple overlays and opening disclosures, and `--motion-exit` (140 ms) for dismissals. Use `--motion-ease-out` for these effects. Prefer the shared dialog, popover, menu, and tooltip primitives so the timing stays consistent. Menus are interactive as soon as they open. Dropdown and context menus can settle into place with a 3 px slide and a light fade. Selects appear immediately. Shared dropdowns and selects fade on dismissal. A provider change can slide the affected composer controls into place using the feedback timing. Tabs, typing, and frequent list actions respond immediately.
- Transition only the properties that need feedback. Prefer opacity or a small transform. Keep sustained motion for activity that is still in progress and pair it with text or a recognizable static state. With reduced motion, CSS effects settle immediately and `scrollBehavior()` makes programmatic scrolling instant. JavaScript and canvas animations also need to respect the preference.
- Use sentence case and action-led labels such as “New job”, “Retry connection”, and “Save API settings”. Use the same term for the same thing. Saved agents and teams live under **Agents**, active execution work lives under **Threads**, and a configured **provider account** is distinct from its model. Keep the account’s display name where users need to choose or verify it.

## Guide people through the interface

Apply the [Jait Bible rule for agent guidance](../openspec/JAIT-BIBLE.md#let-agents-operate-jait-and-guide-the-user-on-screen) to new and existing controls. Use the [interface scenarios](../openspec/changes/define-agent-ui-control/specs/agent-ui-control/spec.md) when reviewing a guided interaction.

- Use the catalog page ID and the existing [Web guide](mcp-ui-guide.md) for all pages. Render the real page beside chat. Use the same navigation for the picker, page shortcuts, message links and tool results. Preserve parameters on links to specific records. A walkthrough must leave saved preferences, read receipts, drafts and the chat URL alone.
- Register a page-local name and static explanation in [guide-targets.ts](../apps/web/src/components/app-shell/guide-targets.ts). Use `guideTarget` for pointing, `guideButton` for safe navigation and `guideTab` for controlled tabs. Keep private values out of names and explanations. Only explicit handlers can run. Test the complete page in the [Web walkthrough](../tests/e2e/ui-guide.spec.ts).
- Keep the same chat and draft in a floating, non-modal panel. Leave the page interactive. Show who is guiding, with **Pause** and **Stop** in reach. Offer keyboard and touch controls to move, pin, minimize and reopen chat.
- Keep the panel still while it fits. If it covers the next target, move it to the nearest free space. Respect a pin. On narrow screens, dock or minimize chat so the target and its actions stay usable. Never cover an approval or move a control under the user's pointer.
- Reveal one target at a time. Pair a temporary outline or soft glow with a short, accessible explanation. Keep focus and selection distinct. The highlight stays aligned through scrolling and resizing, passes clicks through and clears when the step ends. Honor reduced motion.
- Let the user take over immediately. Preserve drafts and the user's place. Offer a way back to the starting view. If the target disappears, stop and explain the gap.

## Check before merging a UI change

- Compare the changed component with at least one counterpart where it serves the same role. Inspect the rendered page at a desktop width and 390 px, and check 320 CSS px reflow where the region can appear full width. Check text resize to 200%, long values, and real pane widths for wrapping or clipping. [WCAG 2.2 reflow](https://www.w3.org/TR/WCAG22/#reflow)
- Verify default, selected or focused, loading, empty, and error states that the change affects. Exercise keyboard and touch for changed controls, and check both themes if color or surfaces change. Check reduced motion when adding motion.
- Attach a screenshot or brief recording for a visible change, and run the relevant browser checks in the [UI Playwright suite](../tests/e2e/playwright.ui.config.ts) or gateway-backed suite as appropriate. Record material exceptions with the reason and the verification performed.

Adapted from Jakub Krehel’s design skills for interface review, accessibility, layout, writing, typography, color, UI polish, and motion. The Jait values follow our existing stack and density. [Upstream skills](https://github.com/jakubkrehel/skills)

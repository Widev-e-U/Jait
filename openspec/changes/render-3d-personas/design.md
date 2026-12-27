## Approach
Use the five original 3D models with ten persona palettes. Render transparent portraits offline, plus closed-eye frames for the web. Keep the existing SVG viewport for status and sizing. A live 3D scene per chat row would add GPU and battery costs. Drawing the characters again with gradients would leave another illustration to maintain and would not match the homepage.
Use the existing shared PNGs for system notifications and Wear OS. Keep the React renderer and composer markup on the same asset lookup. Limit the visual change to persona artwork.

## Deployment and compatibility
Preserve the deployed source snapshot and its fallback during local rollout. No database migration or API change. Existing emoji mappings, initial fallback and badge semantics stay intact. Verify small sizes, motion preferences, asset loading in the production bundle, and private-data-free capture before publication.

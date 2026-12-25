# Atalaya's website

One static page, built with [Astro](https://astro.build). Its text comes from the README of the app, and its pictures are the app's own board and reading view drawn in HTML over the invented repositories of `fixtures/board.json`.

```bash
npm ci
npm run dev      # http://localhost:4321
npm run build    # writes dist/
```

Node comes from `.nvmrc`. `wrangler.jsonc` serves `dist/` as static assets on Cloudflare: `npx wrangler deploy` after a build.

`public/assets/` is the layout, motion and diagram kit the page is built on, [taste-skill](https://github.com/Leonxlnx/taste-skill) (MIT), kept as it came: the page's own CSS is `public/page.css`.

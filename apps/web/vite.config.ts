import { cpSync, createReadStream, existsSync, readdirSync, readFileSync, realpathSync, statSync } from 'node:fs'
import { dirname, join, normalize, sep } from 'node:path'
import { fileURLToPath } from 'node:url'

import react from '@vitejs/plugin-react'
import type { Plugin } from 'vite'
import { configDefaults, defineConfig } from 'vitest/config'

// The e2e smoke tests (e2e/) point the proxy at their own throwaway server.
const apiTarget = process.env.AGENT_WORKSPACE_API_PROXY_TARGET ?? 'http://127.0.0.1:3100'

// Whiteboards draw with Excalidraw, which loads its fonts at run time. They're
// served from the app itself (font-src 'self'), at /excalidraw-assets/fonts.
const excalidrawFonts = realpathSync(
  join(dirname(fileURLToPath(import.meta.url)), 'node_modules/@excalidraw/excalidraw/dist/prod/fonts'),
)

function excalidrawAssets(): Plugin {
  return {
    name: 'excalidraw-assets',
    configureServer(server) {
      server.middlewares.use('/excalidraw-assets/fonts', (request, response, next) => {
        const path = normalize(join(excalidrawFonts, decodeURIComponent((request.url ?? '').split('?')[0])))
        if (!path.startsWith(excalidrawFonts + sep) || !existsSync(path) || !statSync(path).isFile()) return next()
        response.setHeader('content-type', 'font/woff2')
        createReadStream(path).pipe(response)
      })
    },
    // Excalidraw falls back to a public CDN for any font, which the policy
    // blocks and which would tell a third party who opens boards. Point the
    // fallback at the same copy.
    transform(code, id) {
      if (!id.includes('@excalidraw/excalidraw/dist/') || !code.includes('ASSETS_FALLBACK_URL')) return null
      const replaced = code.replace(
        /"ASSETS_FALLBACK_URL",`https:\/\/esm\.sh\/.*?\/dist\/prod\/`/,
        '"ASSETS_FALLBACK_URL",new URL("/excalidraw-assets/",window.location.origin).toString()',
      )
      if (replaced.includes('esm.sh')) throw new Error(`Excalidraw's font fallback changed shape in ${id}`)
      return { code: replaced, map: null }
    },
    writeBundle(options) {
      if (options.dir) cpSync(excalidrawFonts, join(options.dir, 'excalidraw-assets/fonts'), { recursive: true })
    },
  }
}

// AWD-75: the module manifests (`modules/*.json`, which the server reads too)
// as small build-time projections, so each part of the app bundles only the
// ownership it asks for: `virtual:modules/slots/<kind>` is that kind's
// [pattern, module] claims, in module and then manifest order;
// `virtual:modules/switchable` the modules that can be off, and
// `virtual:modules/thing-owners` the module declaring each kind of thing,
// `virtual:modules/names` each module's name and `virtual:modules/places` its own
// place in a project. One module per kind, so the
// first page load doesn't carry the palette's or Home's claims.
const SLOT_KINDS = ['pages', 'parts', 'sidebar', 'home', 'settings', 'palette', 'shortcuts', 'slash', 'setup'] as const
const manifestsDir = join(dirname(fileURLToPath(import.meta.url)), '..', '..', 'modules')

// A slash command is a name, or (C2.24) a command that runs an operation.
type SlashEntry = string | { name: string }
type Manifest = {
  name?: string
  switchable?: boolean
  slots?: Record<string, Array<string | SlashEntry> | undefined>
  things?: Array<{ kind: string }>
  place?: string
}

const claimOf = (entry: string | SlashEntry) => (typeof entry === 'string' ? entry : entry.name)

function readManifests(): Array<{ id: string; file: string; manifest: Manifest }> {
  return readdirSync(manifestsDir)
    .filter((file) => file.endsWith('.json') && file !== 'presets.json')
    .sort()
    .map((file) => ({
      id: file.slice(0, -'.json'.length),
      file: join(manifestsDir, file),
      manifest: JSON.parse(readFileSync(join(manifestsDir, file), 'utf8')) as Manifest,
    }))
}

function moduleProjections(): Plugin {
  const prefix = 'virtual:modules/'
  return {
    name: 'module-projections',
    resolveId: (id) => (id.startsWith(prefix) ? `\0${id}` : null),
    load(id) {
      if (!id.startsWith(`\0${prefix}`)) return null
      const what = id.slice(prefix.length + 1)
      const manifests = readManifests()
      for (const { file } of manifests) this.addWatchFile(file)
      if (what === 'switchable') {
        return `export default ${JSON.stringify(manifests.filter(({ manifest }) => manifest.switchable === true).map(({ id }) => id))}`
      }
      if (what === 'thing-owners') {
        const things = manifests.flatMap(({ id, manifest }) => (manifest.things ?? []).map(({ kind }) => [kind, id]))
        return `export default ${JSON.stringify(Object.fromEntries(things))}`
      }
      if (what === 'slash-commands') {
        // The commands that run an operation, with their module (C2.24).
        const commands = manifests.flatMap(({ id, manifest }) =>
          (manifest.slots?.slash ?? []).flatMap((entry) => (typeof entry === 'string' ? [] : [{ ...entry, module: id }])),
        )
        return `export default ${JSON.stringify(commands)}`
      }
      if (what === 'places') {
        // Each module's own place in a project, a layout part (AWD-383).
        return `export default ${JSON.stringify(Object.fromEntries(manifests.flatMap(({ id, manifest }) => (manifest.place ? [[id, manifest.place]] : []))))}`
      }
      if (what === 'names') {
        return `export default ${JSON.stringify(Object.fromEntries(manifests.map(({ id, manifest }) => [id, manifest.name ?? id])))}`
      }
      const kind = what.startsWith('slots/') ? what.slice('slots/'.length) : ''
      if (!(SLOT_KINDS as readonly string[]).includes(kind)) this.error(`unknown module projection ${id}`)
      // Each module's patterns once under its id, in manifest order, spread
      // back into the same [pattern, module] pairs in the same order: the
      // first page carries the page and shortcut claims, so this keeps them
      // short.
      const grouped = manifests
        .map(({ id, manifest }) => [id, (manifest.slots?.[kind] ?? []).map(claimOf)] as const)
        .filter(([, patterns]) => patterns.length > 0)
      return `export default ${JSON.stringify(grouped)}.flatMap(([m, ps]) => ps.map((p) => [p, m]))`
    },
  }
}

// Excalidraw and what it pulls in (diagram parsers, maths, locales) load only
// on a whiteboard. Their chunks go under assets/whiteboard/ so the web budget
// can hold them to their own limit; see scripts/web-budget-lib.mjs.
const appPackages = new Set(
  Object.keys(
    (JSON.parse(readFileSync(join(dirname(fileURLToPath(import.meta.url)), 'package.json'), 'utf8')) as {
      dependencies: Record<string, string>
    }).dependencies,
  ).filter((name) => name !== '@excalidraw/excalidraw'),
)

function packageOf(id: string) {
  const at = id.lastIndexOf('node_modules/')
  if (at < 0) return null
  const [first, second] = id.slice(at + 'node_modules/'.length).split('/')
  return first.startsWith('@') ? `${first}/${second}` : first
}

// The page editor (Tiptap on ProseMirror, and Yjs) loads only when a page
// opens for writing (src/memory/live). Its chunks go under assets/editor/,
// held to their own limit in scripts/web-budget-lib.mjs. Checked before the
// whiteboard's rule, which would take chunks of ProseMirror's packages too.
const EDITOR_PACKAGES = /^(?:@tiptap\/.+|prosemirror-.+|yjs|lib0|y-protocols|orderedmap|rope-sequence|w3c-keyname)$/

function isEditorChunk(moduleIds: readonly string[]) {
  return moduleIds
    .map((id) => id.split(sep).join('/'))
    .some((id) => !id.startsWith('\0') && (id.includes('/src/memory/live/') || EDITOR_PACKAGES.test(packageOf(id) ?? '')))
}

function isWhiteboardChunk(moduleIds: readonly string[]) {
  const ids = moduleIds.map((id) => id.split(sep).join('/')).filter((id) => !id.startsWith('\0'))
  if (ids.some((id) => id.includes('/src/whiteboards/BoardCanvas') || packageOf(id) === '@excalidraw/excalidraw')) {
    return true
  }
  return ids.length > 0 && ids.every((id) => {
    const name = packageOf(id)
    return name !== null && !appPackages.has(name)
  })
}

// What the first page always loads: the entry and everything it imports
// outright. A page loaded later needn't list these among what to fetch with
// it, and those lists ride in the first page's own download.
const firstLoad = new Set<string>()

function rememberFirstLoad(): Plugin {
  return {
    name: 'remember-first-load',
    generateBundle: {
      order: 'pre',
      handler(_options, bundle) {
        firstLoad.clear()
        const add = (file: string) => {
          const chunk = bundle[file]
          if (firstLoad.has(file) || chunk?.type !== 'chunk') return
          firstLoad.add(file)
          chunk.imports.forEach(add)
        }
        for (const chunk of Object.values(bundle)) if (chunk.type === 'chunk' && chunk.isEntry) add(chunk.fileName)
      },
    },
  }
}

export default defineConfig({
  plugins: [rememberFirstLoad(), react(), excalidrawAssets(), moduleProjections()],
  build: {
    modulePreload: {
      resolveDependencies: (_file, dependencies, { hostType }) =>
        hostType === 'js' ? dependencies.filter((file) => !firstLoad.has(file)) : dependencies,
    },
    rollupOptions: {
      output: {
        chunkFileNames: (chunk) =>
          isEditorChunk(chunk.moduleIds)
            ? 'assets/editor/[name]-[hash].js'
            : isWhiteboardChunk(chunk.moduleIds)
              ? 'assets/whiteboard/[name]-[hash].js'
              : 'assets/[name]-[hash].js',
        assetFileNames: (asset) =>
          (asset.names ?? []).some((name) => name.startsWith('BoardCanvas'))
            ? 'assets/whiteboard/[name]-[hash][extname]'
            : 'assets/[name]-[hash][extname]',
      },
    },
  },
  server: {
    host: '127.0.0.1',
    port: 5173,
    proxy: {
      '/api': apiTarget,
      // The live connection (docs/contracts/live.md).
      '/live': {
        target: apiTarget,
        ws: true,
      },
      '/health': apiTarget,
      // What the app reads at start (H1.41).
      '/client-config': apiTarget,
      // A connected module's framed panel (M1.15): the server's host page
      // and its stylesheet.
      '/panel-frame': apiTarget,
      // Single sign-on comes back here from WorkOS, and the server finishes it.
      '/auth/workos': apiTarget,
      // An agent's one-time setup link (the server answers it, not the app).
      '/connect/agent': apiTarget,
      // The program a linked computer runs (AWD-351).
      '/link.sh': apiTarget,
      '/link.pyz': apiTarget,
    },
  },
  test: {
    environment: 'jsdom',
    setupFiles: './src/test/setup.ts',
    // Keep the root check command usable on a single-worker test host.
    ...(process.env.AW_WEB_SINGLE_WORKER === '1' ? { fileParallelism: false, maxWorkers: 1, maxConcurrency: 1 } : {}),
    // Playwright owns e2e/*.spec.ts; vitest would try to run them otherwise.
    exclude: [...configDefaults.exclude, 'e2e/**'],
    // Full-App tests take 0.1 to 2.5 seconds on an idle machine (W1.34
    // measured them); twice the default leaves room for a busy CI host. A
    // test that needs longer says so itself.
    testTimeout: 10_000,
  },
})

// Test-only module loader (SPEC-0014 §4.14, WP-7.8). Node's built-in type
// stripping handles `.ts`, but not JSX or CSS. esbuild transforms `.tsx` with
// the automatic runtime here and turns a CSS import into an empty module, so a
// component test can mount the real component tree. Dev-only: nothing here
// enters the production bundle.
//
// Hooks are synchronous because `module.registerHooks` runs them in-thread;
// `transformSync`/`readFileSync` keep that contract.
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { transformSync } from "esbuild";

const TSX = /\.tsx$/;
const CSS = /\.css$/;
const EXTENSIONLESS = /^\.{1,2}\/[^/]*$/;
const HAS_EXTENSION = /\.[a-z]+$/i;

/**
 * Node ESM needs explicit extensions; the app's bundler resolves extensionless
 * relative imports (`./messages`). Retry those with the two source extensions
 * so a test can import the real tree unchanged.
 */
export function resolve(specifier, context, nextResolve) {
  try {
    return nextResolve(specifier, context);
  } catch (error) {
    if (EXTENSIONLESS.test(specifier) && !HAS_EXTENSION.test(specifier)) {
      for (const extension of [".ts", ".tsx"]) {
        try {
          return nextResolve(specifier + extension, context);
        } catch {
          // Try the next extension.
        }
      }
    }
    throw error;
  }
}

export function load(url, context, nextLoad) {
  if (TSX.test(url)) {
    const file = fileURLToPath(url);
    const { code } = transformSync(readFileSync(file, "utf8"), {
      loader: "tsx",
      format: "esm",
      jsx: "automatic",
      target: "esnext",
      sourcefile: file,
      sourcemap: "inline",
    });
    return { format: "module", source: code, shortCircuit: true };
  }
  if (CSS.test(url)) {
    return {
      format: "module",
      source: 'export default "";',
      shortCircuit: true,
    };
  }
  return nextLoad(url, context);
}

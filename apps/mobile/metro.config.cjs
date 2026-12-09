const { getDefaultConfig } = require('expo/metro-config')
const { existsSync } = require('node:fs')
const { dirname, resolve, sep } = require('node:path')

const config = getDefaultConfig(__dirname)
const uiSharedSource = resolve(__dirname, '../../packages/ui-shared/src') + sep

config.resolver.resolveRequest = (context, moduleName, platform) => {
  // The shared package uses NodeNext .js specifiers for its TypeScript source.
  if (context.originModulePath.startsWith(uiSharedSource) && moduleName.startsWith('./') && moduleName.endsWith('.js')) {
    const source = `${moduleName.slice(0, -3)}.ts`
    if (existsSync(resolve(dirname(context.originModulePath), source))) {
      return context.resolveRequest(context, source, platform)
    }
  }
  return context.resolveRequest(context, moduleName, platform)
}

module.exports = config

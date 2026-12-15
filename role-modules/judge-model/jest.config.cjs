const base = require('../../jest.config.base.cjs')(__dirname);

module.exports = { ...base, transform: { ...base.transform, '^.+\\.md$': require.resolve('./markdown_text.cjs') }, moduleFileExtensions: [...base.moduleFileExtensions, 'md'] };

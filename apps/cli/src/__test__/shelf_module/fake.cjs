// The module calls no vendor, but a module that is tested with the kit's fake names one: this answers nothing in particular.
const { createServer } = require('node:http');

createServer((request, response) => response.end('{}')).listen(0, '127.0.0.1', function listening() {
  console.log(`listening http://127.0.0.1:${this.address().port}`);
});

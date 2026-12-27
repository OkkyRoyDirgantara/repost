// Takes the place of `@faker-js/faker/locale/en`.
//
// postman-collection loads faker.js 5.5.3 for the values of variables like {{$randomCity}}. A text
// given to `faker.fake` can run code there (GHSA-qxc2-j82w-r537). That is repaired only in 10.5.0,
// which postman-collection cannot load. The folders that point to this stub never need these values,
// so they do not install faker.js at all: loading works, and each use is an error.
//
// Remove this folder when postman-collection takes a repaired faker.js.
const missing = (name) => new Proxy(() => {
  throw new Error(`${name} is not available: see tools/faker-stub`);
}, { get: (_, key) => missing(`${name}.${String(key)}`) });

module.exports = missing('faker');

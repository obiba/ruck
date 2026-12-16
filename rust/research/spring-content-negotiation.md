# Spring MVC content negotiation (Accept → Content-Type or 406)

How Rock (Spring Boot 4.2, Spring Framework 7.1.0, Jetty 12.1, Jackson 3.1.8) picks a response
Content-Type from the request's Accept header. Ported in `rock-core/src/media.rs`.

Sources: `javap -c -p` on the jars inside `rock-2.3-SNAPSHOT.jar` (`BOOT-INF/lib/spring-core-7.1.0.jar`,
`spring-web-7.1.0.jar`, `spring-webmvc-7.1.0.jar`), and a Java harness that calls the real classes
with those jars (proxied HttpServletRequest/HttpServletResponse, real `RequestResponseBodyMethodProcessor`,
`HttpEntityMethodProcessor`, `ProducesRequestCondition`, `HeaderContentNegotiationStrategy`, converters
from `HttpMessageConverters.forServer().registerDefaults()` with a UTF-8 `StringHttpMessageConverter`,
as Boot configures it). Every vector in the Rust tests is that harness's answer. 12,000 random Accept
headers also gave the same answers in Rust and Java. The harness is not kept in the repo.

## 1. Where negotiation happens

There are two steps. Both read the same parsed Accept list, which is cached in the request
attribute `ProducesRequestCondition.MEDIA_TYPES_ATTRIBUTE`.

1. **Mapping** (only for handlers with `produces`): `RequestMappingInfoHandlerMapping` →
   `ProducesRequestCondition.getMatchingCondition(request)`. If no candidate matches, it calls
   `handleNoMatch` → `PartialMatchHelper.hasProducesMismatch()` → `HttpMediaTypeNotAcceptableException`
   (406). That check comes after the method check (405) and the consumes check (415), and before
   the params check (400). If a handler matches, `handleMatch` stores the matched `produces` types
   in `HandlerMapping.PRODUCIBLE_MEDIA_TYPES_ATTRIBUTE`.
2. **Writing**: `AbstractMessageConverterMethodProcessor.writeWithMessageConverters(T, MethodParameter,
   ServletServerHttpRequest, ServletServerHttpResponse)` is used for `@ResponseBody` and
   `ResponseEntity`, through `RequestResponseBodyMethodProcessor` and `HttpEntityMethodProcessor`.

When the response Content-Type is already set and concrete (for example
`ResponseEntity.ok().contentType(...)`, which Rock uses on all its octet-stream and `/_log`
handlers), step 2 skips negotiation and writes that type. A converter must still `canWrite` it.

## 2. Parsing the Accept header

`HeaderContentNegotiationStrategy.resolveMediaTypes`:

- `getHeaderValues("Accept")` is null (no header) → `MEDIA_TYPE_ALL_LIST` (`*/*`).
- Otherwise it calls `MediaType.parseMediaTypes(List<String>)`, then `MimeTypeUtils.sortBySpecificity`.
  An empty result → `*/*`, so an empty `Accept:` header and `,,,` both mean `*/*`.
- If parsing throws `InvalidMediaTypeException` or `InvalidMimeTypeException`, it throws
  `HttpMediaTypeNotAcceptableException("Could not parse 'Accept' header …")`. **The status is 406,
  not 400.** On the mapping path the same failure makes `getMatchingCondition` return null
  (it catches `HttpMediaTypeException`), which also ends in a 406.
- Several Accept lines: each line is tokenized on its own, then the lists are concatenated. The
  Rust API takes one string, so join the lines with `", "` first. This only differs from Spring
  when a line has an unbalanced quote.

`MimeTypeUtils.tokenize(String)` splits the header into media types:
- If the header has no `"`, it uses `splitByComma`: split on every `,`, trim each piece, drop empty pieces.
- If it has a `"`, a `"` toggles quoted mode, a `,` outside quotes splits, and a `\` skips the next
  character (inside or outside quotes). Pieces are trimmed (`String.trim`, so chars <= U+0020) and
  empty pieces are dropped.
- So `application/json,,` is `[application/json]`, `application/json;foo="a,b", text/plain` is two
  types, and `application/json;foo=a\,text/plain` (no quote) splits after the `\`, which leaves an
  invalid value.

Each piece goes to `MimeTypeUtils.parseMimeType`. That uses a `ConcurrentLruCache`, except for
`multipart*` types, and has no effect on results. The parser itself is new in 7.1:
`MimeTypeUtils.MimeTypeParser` runs a character state machine, `MimeTypeUtils.ParserState`, with
these states: INITIAL, TYPE, SUBTYPE, PARAM_SEPARATOR, WHITESPACE, PARAM_NAME, PARAM_NAME_END,
PARAM_VALUE_START, PARAM_VALUE_TOKEN, PARAM_VALUE_QUOTED, PARAM_VALUE_ESCAPED. Only `' '` and `'\t'`
count as whitespace. The rules:

- **Type**: runs until `/`. An empty type is an error. If `;`, a space or end of input comes first,
  the bare type must be exactly `*` (then it means `*/*`). Anything else fails with
  "does not contain '/'", so `application` is invalid and `*` and `*;q=0.5` are valid.
- **Subtype**: runs until `;`, a space or a tab, so `application/json/x` gives the subtype `json/x`,
  which fails the token check. Whitespace after the subtype is allowed before `;`. Any other
  character there is an error (`application/js on`).
- **Parameters**: `;` can repeat (`application/json; ;` is valid). A name followed by `=`, or by
  spaces and then `=`, is valid (`foo = bar`). These are errors: `=` with no name, a name with no
  value (`;q`, `;q=`, `;foo;`), and a duplicate name, compared without case (`foo=a;FOO=b`). Values
  are a token or a `"..."` string with `\` escapes. After a closing quote only whitespace or `;` may
  follow. An unterminated quote keeps the raw `"abc`, which then fails the token check.
- `buildMimeType`: a `*` type with a non-`*` subtype is an error (`*/json`).
- `MimeType(type, subtype, params)` checks that type and subtype are non-empty RFC 2616 tokens
  (`MimeType.TOKEN`: ASCII 33..126 minus `()<>@,;:\"/[]?={}`). It lower-cases type and subtype
  (`Locale.ROOT`). Parameter names must be tokens. A value must be non-empty and either a token or
  quoted (`"..."` or `'...'`, see `isQuotedString`). A `charset` value must resolve with
  `Charset.forName(unquote(v))`, so `charset=foo` makes the header unparsable (406). Non-ASCII is
  accepted only inside quotes.
- `MediaType(MimeType)` → `MediaType.checkParameters`: `q` (any case) must satisfy
  `Double.parseDouble(unquote(v))` in [0, 1]. Java parsing accepts `.5`, `0.5f`, `1e-1`, `"0.5"`,
  `'0.5'` and also hex (`0x1p-1`). The Rust port refuses hex.
- Parameter names keep their case, values are kept raw (quotes included), and the order is kept
  (`LinkedCaseInsensitiveMap`).

**Limit**: `MimeTypeUtils.sortBySpecificity` throws `InvalidMimeTypeException("Too many elements")`
for more than 50 types, so 51 types in the Accept header give a 406. Spring has no length limit of
its own. Jetty's request header limit (8 KiB by default, Boot `server.max-http-request-header-size`)
applies first and gives a 431.

## 3. Ordering: `MimeTypeUtils.sortBySpecificity` (Spring 7)

The sort is a stable bubble sort (`MimeTypeUtils.bubbleSort`) that swaps neighbours when
`left.isLessSpecific(right)`. `MediaType.isLessSpecific(o)` is `o.isMoreSpecific(this)`.

**Quality still counts.** `MediaType.isMoreSpecific(other)` compares q first: a higher q is more
specific. When q values are equal, `MimeType.isMoreSpecific` decides:
1. A concrete type beats a wildcard type (`*`).
2. A concrete subtype beats a wildcard subtype. `*` and `*+suffix` both count as wildcard
   subtypes (`isWildcardSubtype`).
3. For the same type and subtype, more parameters wins. The `q` parameter counts here too.
4. Otherwise the two types are not ordered, and the stable sort keeps the header order
   (`application/xml, application/json` stays in that order).

`q=0` is **not** excluded anywhere. It only sorts last: `application/json;q=0` gets a 200
`application/json`, and `*/*;q=0` behaves like `*/*`.

## 4. Compatibility

`MimeType.isCompatibleWith` is symmetric:
- If either type is `*`, they are compatible.
- Otherwise the types must be equal. Then:
  - Equal subtypes are compatible.
  - If neither subtype is a wildcard, they are not compatible.
  - If either subtype is exactly `*`, they are compatible.
  - If one subtype is `*+x` (a wildcard with suffix `x`), it is compatible when the other subtype
    is `x` or also ends in `+x`. So `application/*+json` is compatible with
    `application/vnd.x+json` and with `application/json`.

`MimeType.includes`, which is directional, is used only to rank handlers (section 7).

## 5. Selecting the type (`writeWithMessageConverters`)

1. **Acceptable types**: the sorted list from section 2.
2. **Producible types** (`getProducibleMediaTypes`): taken from `PRODUCIBLE_MEDIA_TYPES_ATTRIBUTE`
   when it is set (the matched `produces` types). Otherwise it is the union, in converter order, of
   `getSupportedMediaTypes(valueClass)` of every converter that `canWrite` the value type. If that
   union is empty, it is `*/*`. The server converters are, in order: ByteArray
   `[application/octet-stream, */*]`, String `[text/plain, */*]`, Form, Resource, ResourceRegion,
   Multipart, and JacksonJson `[application/json, application/*+json]`
   (`JacksonJsonHttpMessageConverter.DEFAULT_JSON_MIME_TYPES`; `application/problem+json` is added
   only for ProblemDetail). That gives:
   - JSON object: `[application/json, application/*+json]`
   - `String` / `ResponseEntity<String>`: `[text/plain, */*, application/json, application/*+json]`
   - `byte[]`: `[application/octet-stream, */*, application/json, application/*+json]`
3. **Compatible types** (`determineCompatibleMediaTypes`): for each acceptable type `a`, in sorted
   order, and each producible type `p` with `a.isCompatibleWith(p)`, keep `getMostSpecificMediaType(a, p)`.
   That method copies `a`'s q onto `p` (`copyQualityValue`) and returns that copy if it is more
   specific than `a`, otherwise `a` itself. The results go into a `LinkedHashSet`, so duplicates by
   `MimeType.equals` are dropped (type and subtype ignore case, charset compared as a Charset, other
   values compared after unquoting).
4. If nothing is compatible, the handler throws `HttpMediaTypeNotAcceptableException` (406).
5. `sortBySpecificity(compatible)`. Then the first concrete type wins. If a wildcard comes first and
   it is `*/*` or `application/*` (`ALL_APPLICATION_MEDIA_TYPES`), the result is
   `application/octet-stream`. Other wildcards (`text/*`) are skipped.
6. `selected.removeQualityValue()` removes `q` in any case. **Every other Accept parameter stays.**
   When the Accept type has more parameters than the producible type, it wins in step 3, so
   `Accept: application/json;foo=bar;q=0.5` gives `Content-Type: application/json;foo=bar`, and
   `application/vnd.x+json;v=1` stays as it is. Type and subtype come out lower-cased
   (`Application/Json` gives `application/json`).
7. The first converter that `canWrite(valueClass, selected)` writes the body. If none can, a
   non-null body with a preset Content-Type, or with `PRODUCIBLE_MEDIA_TYPES_ATTRIBUTE` set, throws
   `HttpMessageNotWritableException` (**500**). Otherwise it throws
   `HttpMediaTypeNotAcceptableException` (406).

### Converter header rules (the exact Content-Type string)

`AbstractHttpMessageConverter.addDefaultHeaders`, and its overrides, build the final header:
- **Jackson** (`AbstractJacksonHttpMessageConverter.canWrite(ResolvableType, Class, MediaType)`): the
  selected type must be compatible with `application/json` or `application/*+json`. If it has a
  charset, `Charset.name()` must be in `ENCODINGS`, which holds the `JsonEncoding` names (UTF-8,
  UTF-16BE, UTF-16LE, UTF-32BE, UTF-32LE) plus US-ASCII. So `charset=utf-16` (canonical UTF-16) and
  `charset=ISO-8859-1` cannot be written: 406 without `produces`, 500 with it. Jackson adds no
  charset, so the header is the selected type as it is.
- **String** (`StringHttpMessageConverter.addDefaultHeaders`): a concrete type compatible with
  `application/json` or `application/*+json` is used as it is. Otherwise `application/octet-stream`
  becomes the default type `text/plain`, and a type without a charset gets `;charset=UTF-8`
  appended (Boot's charset). So `Accept: application/octet-stream` on a String body gives
  `text/plain;charset=UTF-8`, and `image/png` gives `image/png;charset=UTF-8`.
- **ByteArray**: the selected type as it is (`application/octet-stream`, `text/html`).

The header string is `MimeType.toString()`: `type/subtype;name=value`, with no spaces, names in
their original case and values raw.

## 6. Handlers with `produces` (`ProducesRequestCondition.getMatchingCondition`)

- A CORS pre-flight gets the empty condition. A condition with no expressions matches as it is.
- The accepted list is resolved (section 2) and cached. A parse error returns null, which means no
  match and then 406.
- Each `ProduceMediaTypeExpression.match(accepted)` checks whether some accepted type `a` satisfies
  `produce.isCompatibleWith(a)` and `matchParameters(a)`. `matchParameters` passes unless both sides
  have a non-blank value for the same parameter and the values differ, ignoring case. The matching
  expressions form the new condition.
- If none matches but `*/*` is among the accepted types, the empty condition matches. This cannot
  happen without negated expressions, since `*/*` is compatible with everything.
- Rock's single-type cases: `produces="text/plain"` with `text/*` matches, and with
  `application/json` gives 406. `produces="application/octet-stream"` matches with `*/*` and
  `application/*`.

## 7. Several handlers on one path (Rock: octet-stream vs JSON)

`RequestMappingInfo.compareTo` compares patterns, then params, headers, consumes, and then
**produces** (`ProducesRequestCondition.compareTo(other, request)`):
- Go through the sorted accepted types. For each type `a`:
  - Compare `indexOfEqualMediaType(a)`: the position of the produces type whose type and subtype
    equal `a`, ignoring case, or -1. If the two indices differ, the result is `otherIndex - thisIndex`,
    so the handler that has a match beats the one that does not.
  - If both indices are the same and not -1, compare the expressions (`AbstractMediaTypeExpression.compareTo`,
    via `isMoreSpecific`), then `MimeType.compareTo` (type, then subtype ignoring case, then
    parameter count, then the parameters).
  - Then do the same with `indexOfIncludedMediaType(a)`, which means `a.includes(produce)`.
- `AbstractHandlerMethodMapping.lookupHandlerMethod` sorts the matches and takes the first. If the
  best two compare equal, it throws "Ambiguous handler methods" (500). That needs two handlers with
  the same produces type, which Rock does not have, so the Rust port does not model it.
- **The result for Rock**: with no Accept header, `*/*`, `*`, `application/*`, or a browser Accept,
  the **JSON handler wins over octet-stream**. Both include the request type and have the same
  specificity, so `MimeType.compareTo` decides alphabetically, and `json` sorts before
  `octet-stream`. With `application/octet-stream, application/json` the octet-stream handler wins.
  With `application/octet-stream;q=0.9, application/json` the JSON handler wins.

## 8. Errors and statuses

| Case | Spring | Status | Rust |
|---|---|---|---|
| Accept unparsable, or more than 50 types | HttpMediaTypeNotAcceptableException ("Could not parse 'Accept' header") | 406 | `Negotiation::InvalidAccept` |
| No compatible type (mapping or writing) | HttpMediaTypeNotAcceptableException | 406 | `Negotiation::NotAcceptable` |
| `produces` matched, but no converter can write the chosen type | HttpMessageNotWritableException | 500 | `Negotiation::NotWritable` |

The error body comes from Boot's error handling and Rock's own handlers. It is not covered here;
record it.

## 9. Rust port limits (`ponytail:` in media.rs)

- Charsets: only UTF-8, US-ASCII, ISO-8859-1, UTF-16/BE/LE, UTF-32/BE/LE and windows-1252, with
  their JDK 21 aliases, are recognized. Any other name Java knows (KOI8-R, Shift_JIS...) gives a
  406 in Rust and passes in Java.
- Hexadecimal q values are refused.
- `pick_handler` does not report ambiguous handlers. `MimeType.compareTo` stops at the parameter count.
- The ProblemDetail branch is not modelled, and neither is the over-50 check on the compatible list
  in step 5 (an uncaught InvalidMimeTypeException in Spring).
- Jetty may re-case the header (`charset=utf-8`). That is unverified: the harness records what
  Spring hands to `HttpServletResponse`.

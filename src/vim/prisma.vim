" Prisma schemas.
if exists('b:current_syntax')
  finish
endif
syntax match prismaBlock +^\s*\(model\|enum\|type\|view\|datasource\|generator\)\>+ nextgroup=prismaName skipwhite
syntax match prismaName contained +\w\++
syntax keyword prismaType String Boolean Int BigInt Float Decimal DateTime Json Bytes Unsupported
syntax match prismaAttr +@@\?\w\+\(\.\w\+\)\?+
syntax keyword prismaFn autoincrement now uuid cuid ulid nanoid dbgenerated env auto sequence
syntax keyword prismaBool true false null
syntax match prismaNumber +\<\d\+\(\.\d\+\)\?\>+
syntax region prismaString start=+"+ skip=+\\.+ end=+"+ oneline
syntax match prismaComment +//.*$+
highlight default link prismaBlock Statement
highlight default link prismaName Function
highlight default link prismaType Type
highlight default link prismaAttr PreProc
highlight default link prismaFn Identifier
highlight default link prismaBool Boolean
highlight default link prismaNumber Number
highlight default link prismaString String
highlight default link prismaComment Comment
let b:current_syntax = 'prisma'

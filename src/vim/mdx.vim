" MDX: Markdown, with imports, exports, JSX tags and {expressions}.
if exists('b:current_syntax')
  finish
endif
runtime! syntax/markdown.vim
unlet! b:current_syntax
syntax include @deckCode syntax/typescript.vim
unlet! b:current_syntax
syntax region mdxModule start=+^\(import\|export\)\>+ end=+^\s*$+ contains=@deckCode keepend
syntax region mdxExpr matchgroup=Special start=+{+ end=+}+ contains=mdxInner,@deckCode keepend extend
syntax region mdxInner contained start=+{+ end=+}+ contains=mdxInner,@deckCode extend
syntax region mdxTag start=+</\?[A-Za-z][A-Za-z0-9.]*+ end=+/\?>+ contains=mdxTagName,mdxAttr,mdxString,mdxExpr
syntax match mdxTagName contained +</\?\zs[A-Za-z][A-Za-z0-9.]*+
syntax match mdxAttr contained +\<[A-Za-z][A-Za-z0-9_-]*\ze=+
syntax region mdxString contained start=+"+ end=+"+
highlight default link mdxTagName Function
highlight default link mdxAttr Type
highlight default link mdxString String
let b:current_syntax = 'mdx'

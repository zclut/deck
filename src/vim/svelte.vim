" Svelte: HTML, with TypeScript or JavaScript in scripts and {braces}.
if exists('b:current_syntax')
  finish
endif
runtime! syntax/html.vim
unlet! b:current_syntax
syntax include @deckCode syntax/typescript.vim
unlet! b:current_syntax
syntax region svelteScript start=+<script\>[^>]*lang=["']\?ts["']\?[^>]*>+ keepend end=+</script>+me=s-1 contains=@deckCode,htmlTag
syntax region svelteExpr matchgroup=svelteBrace start=+{+ end=+}+ contains=svelteInner,svelteBlock,@deckCode containedin=htmlString,htmlValue,htmlTag,htmlTitle,htmlLink,htmlH1,htmlH2,htmlH3 keepend extend
syntax region svelteInner contained start=+{+ end=+}+ contains=svelteInner,@deckCode extend
syntax match svelteBlock contained +[#:/@]\(if\|else\|each\|await\|then\|catch\|key\|snippet\|render\|html\|const\|debug\)\>\( if\>\)\?+
syntax match svelteDirective contained +\<\(on\|bind\|class\|style\|use\|transition\|in\|out\|animate\|let\):[A-Za-z0-9_-]\++ containedin=htmlTag
highlight default link svelteBrace Special
highlight default link svelteBlock Statement
highlight default link svelteDirective Type
let b:current_syntax = 'svelte'

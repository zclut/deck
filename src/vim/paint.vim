" Paints vim with g:deck_palette, which each of deck's themes sets.
if !has('termguicolors') || !exists('g:deck_palette')
  finish
endif
let s:p = g:deck_palette
set background=dark
highlight clear
if exists('syntax_on')
  syntax reset
endif
set termguicolors

function! s:Hi(groups, fg, ...) abort
  let bg = a:0 && a:1 !=# '' ? s:p[a:1] : 'NONE'
  let fg = a:fg ==# '' ? 'NONE' : s:p[a:fg]
  let how = a:0 > 1 ? a:2 : 'NONE'
  for g in split(a:groups)
    execute 'highlight! ' . g . ' guifg=' . fg . ' guibg=' . bg . ' gui=' . how . ' cterm=' . how . ' guisp=NONE'
  endfor
endfunction

function! s:Link(to, groups) abort
  for g in split(a:groups)
    execute 'highlight! link ' . g . ' ' . a:to
  endfor
endfunction

" the window
call s:Hi('Normal', 'fg', 'bg')
call s:Hi('LineNr SignColumn FoldColumn', 'nr')
call s:Hi('CursorLineNr', 'fg')
call s:Hi('CursorLine CursorColumn ColorColumn', '', 'line')
call s:Hi('EndOfBuffer NonText SpecialKey Conceal', 'nr')
call s:Hi('StatusLine TabLineSel', 'fg', 'ui')
call s:Hi('StatusLineNC TabLine TabLineFill', 'nr', 'ui')
call s:Hi('VertSplit WinSeparator', 'ui', 'ui')
call s:Hi('Visual VisualNOS', '', 'sel')
call s:Hi('Search', 'bg', 'type')
call s:Hi('IncSearch CurSearch', 'bg', 'num')
call s:Hi('MatchParen', 'fn', 'sel', 'bold')
call s:Hi('Pmenu', 'fg', 'ui')
call s:Hi('PmenuSel WildMenu', 'fg', 'sel')
call s:Hi('PmenuSbar', '', 'line')
call s:Hi('PmenuThumb', '', 'nr')
call s:Hi('Folded', 'comment', 'line')
call s:Hi('Directory Question MoreMsg ModeMsg', 'fn')
call s:Hi('ErrorMsg Error', 'tag')
call s:Hi('WarningMsg', 'type')
call s:Hi('DiffAdd', 'str', 'line')
call s:Hi('DiffChange', 'type', 'line')
call s:Hi('DiffDelete', 'tag', 'line')
call s:Hi('DiffText', 'bg', 'type')
call s:Hi('SpellBad SpellCap SpellRare SpellLocal', '', '', 'underline')

" the code
call s:Hi('Comment', 'comment')
call s:Hi('String Character', 'str')
call s:Hi('Constant Number Boolean Float', 'num')
call s:Hi('Identifier', 'var')
call s:Hi('Function', 'fn')
call s:Hi('Statement Conditional Repeat Keyword Exception Label PreProc Include Define Macro PreCondit StorageClass Structure', 'kw')
call s:Hi('Operator', 'op')
call s:Hi('Type Typedef', 'type')
call s:Hi('Special SpecialChar SpecialComment Debug', 'special')
call s:Hi('Delimiter Ignore', 'fg')
call s:Hi('Tag Title', 'tag')
call s:Hi('Todo', 'type', '', 'bold')
call s:Hi('Underlined', 'fn', '', 'underline')
call s:Hi('Bold', 'num', '', 'bold')
call s:Hi('Italic', 'kw', '', 'italic')

" Colors of its own for what vim's syntaxes name apart.
call s:Hi('DeckAttr', 'attr')
call s:Hi('DeckText', 'fg')
call s:Link('Tag', 'htmlTagName htmlSpecialTagName htmlTagN xmlTagName xmlTag xmlEndTag jsxTagName tsxTagName tsxIntrinsicTagName svelteBrace')
call s:Link('DeckAttr', 'htmlArg xmlAttrib jsxAttrib tsxAttrib cssAttr cssClassName cssClassNameDot cssValueLength cssValueNumber cssUnitDecorators cssColor svelteDirective')
call s:Link('DeckText', 'htmlTag htmlEndTag htmlTitle cssBraces cssProp typescriptBraces typescriptParens typescriptEndColons typescriptCall typescriptFuncCallArg typescriptDotNotation javaScriptBraces javaScriptParens jsonBraces jsonQuote jsonNoise tomlKeyValueArray')
call s:Link('Identifier', 'jsonKeyword typescriptVariableDeclaration typescriptProp typescriptObjectLabel typescriptMember typescriptIdentifierName yamlBlockMappingKey yamlFlowMappingKey tomlKey shDerefSimple shDerefVar shVariable shVarAssign dockerfileFrom')
call s:Link('Function', 'cssIdentifier typescriptFuncName rustFuncName rustFuncCall pythonFunction pythonDecorator pythonDecoratorName goFunction goFunctionCall shFunction markdownLinkText')
call s:Link('Keyword', 'javaScriptIdentifier javaScriptFunction typescriptVariable typescriptImport typescriptExport typescriptFuncKeyword typescriptArrowFunc typescriptAliasKeyword typescriptInterfaceKeyword typescriptClassKeyword typescriptAsyncFuncKeyword typescriptOperator goDeclaration goDeclType markdownUrl pythonOperator rustStorage')
call s:Link('Type', 'typescriptPredefinedType typescriptTypeReference typescriptClassName typescriptInterfaceName typescriptAliasDeclaration typescriptGlobal rustModPath rustSelf rustLifetime rustEnumVariant rustTrait pythonClass tomlTable tomlTableArray goPackage markdownListMarker markdownOrderedListMarker')
call s:Link('Special', 'pythonBuiltin goBuiltins rustMacro javaScriptRegexpString typescriptRegexpString')
call s:Link('Title', 'markdownH1 markdownH2 markdownH3 markdownH4 markdownH5 markdownH6 markdownHeadingDelimiter')
call s:Link('String', 'markdownCode markdownCodeBlock markdownCodeDelimiter diffAdded')
call s:Link('Bold', 'markdownBold')
call s:Link('Italic', 'markdownItalic')
call s:Link('Tag', 'diffRemoved')
call s:Link('Function', 'diffFile diffLine')
if has('nvim')
  call s:Hi('@variable @punctuation.bracket @punctuation.delimiter', 'fg')
  call s:Hi('@property @variable.member @tag', 'var')
  call s:Hi('@tag.attribute', 'attr')
  call s:Hi('NormalFloat', 'fg', 'ui')
endif
delfunction s:Hi
delfunction s:Link
unlet s:p

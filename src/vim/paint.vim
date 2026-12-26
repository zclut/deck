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
call s:Link('Tag', 'htmlTagName htmlSpecialTagName htmlTagN xmlTagName xmlTag xmlEndTag')
call s:Link('DeckAttr', 'htmlArg xmlAttrib cssAttr cssClassName cssClassNameDot cssIdentifierHash cssValueLength cssValueNumber cssColor')
call s:Link('DeckText', 'htmlTag htmlEndTag htmlTitle cssBraces cssProp jsonBraces jsonQuote jsonNoise tomlKeyValueArray')
call s:Link('Identifier', 'jsonKeyword yamlBlockMappingKey yamlFlowMappingKey tomlKey shDerefSimple shDerefVar shVariable shVarAssign dockerfileFrom')
call s:Link('Function', 'cssIdentifier rustFuncName rustFuncCall pythonFunction pythonDecorator pythonDecoratorName goFunction goFunctionCall shFunction markdownLinkText')
call s:Link('Keyword', 'goDeclaration goDeclType markdownUrl pythonOperator rustStorage')
call s:Link('Type', 'rustModPath rustSelf rustLifetime rustEnumVariant rustTrait pythonClass tomlTable tomlTableArray markdownListMarker markdownOrderedListMarker')
call s:Link('Title', 'markdownH1 markdownH2 markdownH3 markdownH4 markdownH5 markdownH6 markdownHeadingDelimiter')
call s:Link('String', 'markdownCode markdownCodeBlock markdownCodeDelimiter diffAdded')
call s:Link('Bold', 'markdownBold')
call s:Link('Italic', 'markdownItalic')
call s:Link('Tag', 'diffRemoved')
call s:Link('Function', 'diffFile diffLine')
" deck's own syntaxes.
call s:Hi('deckVar deckTag deckRe', 'var')
call s:Hi('deckObj deckTagUp', 'type')
call s:Hi('deckPunct deckText', 'fg')
call s:Hi('deckDeco', 'fn')
call s:Hi('deckB1', 'b1')
call s:Hi('deckB2', 'b2')
call s:Hi('deckB3', 'b3')
call s:Link('DeckAttr', 'deckAttr')
call s:Link('Tag', 'cssTagName cssUnitDecorators deckCssVar cssCustomProp deckEntity jsonKeyword')
call s:Link('Operator', 'cssPseudoClassId cssPseudoClass cssFunctionName cssVendor cssImportant')
call s:Link('DeckText', 'cssFunctionComma cssAttrComma cssNoise cssSelectorOp cssMediaType cssMediaFeature yamlBlockMappingDelimiter yamlKeyValueDelimiter yamlBlockCollectionItemStart rustSigil rustArrowCharacter rustQuestionMark rustAttribute rustIdentifier')
call s:Link('DeckAttr', 'cssAttributeSelector cssAttrRegion goFormatSpecifier')
call s:Link('Comment', 'rustCommentLineDoc rustCommentBlockDoc rustCommentLineDocError')
call s:Link('Function', 'deckFn rustMacro rustAssert rustPanic goBuiltins')
call s:Link('Type', 'deckType rustEnum')
call s:Link('Number', 'deckNum')
call s:Link('Operator', 'deckOp pythonBuiltin')
call s:Link('Keyword', 'cssAtRule cssAtKeyword rustType goType goSignedInts goUnsignedInts goFloats goComplexes goPackage yamlBlockScalarHeader pythonBoolean')
call s:Link('String', 'yamlBlockString yamlPlainScalar yamlNodeTag yamlAnchor yamlAlias jsonString')
if has('nvim')
  call s:Hi('@variable @punctuation.bracket @punctuation.delimiter', 'fg')
  call s:Hi('@property @variable.member @tag', 'var')
  call s:Hi('@tag.attribute', 'attr')
  call s:Hi('NormalFloat', 'fg', 'ui')
endif
delfunction s:Hi
delfunction s:Link
unlet s:p

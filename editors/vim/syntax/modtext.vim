" Vim syntax file
" Language:    %Text (ModText)
" Maintainer:  The ModText Authors
" URL:         https://github.com/modtext/modtext
" License:     MIT OR Apache-2.0
"
" Follows the "Syntax reference" in README.mt.  To have literal blocks which name a language
" highlighted as that language, list the languages before the file is loaded:
"
"     let g:modtext_fenced_languages = ['rust', 'sh', 'viml=vim']

if exists('b:current_syntax')
  finish
endif

let s:cpo_save = &cpo
set cpo&vim

syn spell toplevel
syn case match
" A literal block can be long, and what is in it must not be read as markup.
syn sync minlines=200

" --- Text ------------------------------------------------------------------------------------

" A backslash makes the next character literal.
syn match modtextEscape /\\./ contains=@NoSpell

" What may appear within text.
syn cluster modtextInline contains=modtextEscape,modtextBold,modtextItalic,modtextUnderline,modtextStrike,modtextLiteral,@modtextBlock

" A style symbol opens after the start of the text, whitespace or punctuation and before
" something other than whitespace; it closes after something other than whitespace and before
" the end of the text, whitespace or punctuation.  A style cannot outlast its paragraph.
"
" Vim draws text with the attributes of the innermost group alone, so italic within bold has
" to be a group of its own which asks for both.  There is a group for every set of styles,
" reached by each style which could have been the last to open: within modtextBold, a slash
" opens modtextBoldItalicByItalic.
let s:styles = [
      \ ['Bold', '\*', 'bold'],
      \ ['Italic', '/', 'italic'],
      \ ['Underline', '_', 'underline'],
      \ ['Strike', '\~', 'strikethrough'],
      \ ]

" The group for a set of styles, given as bits, which the style numbered `last` opened.
function! s:Group(set, last) abort
  let l:names = ''
  let l:count = 0
  for l:index in range(len(s:styles))
    if and(a:set, float2nr(pow(2, l:index)))
      let l:names .= s:styles[l:index][0]
      let l:count += 1
    endif
  endfor
  return 'modtext' . l:names . (l:count > 1 ? 'By' . s:styles[a:last][0] : '')
endfunction

for s:set in range(1, 15)
  let s:attributes = []
  for s:index in range(len(s:styles))
    if and(s:set, float2nr(pow(2, s:index)))
      call add(s:attributes, s:styles[s:index][2])
    endif
  endfor
  for s:last in range(len(s:styles))
    let s:bit = float2nr(pow(2, s:last))
    if !and(s:set, s:bit)
      continue
    endif
    " Within these styles, each style not among them opens the group which adds it.
    let s:within = ['modtextEscape', 'modtextLiteral', '@modtextBlock']
    for s:next in range(len(s:styles))
      let s:other = float2nr(pow(2, s:next))
      if !and(s:set, s:other)
        call add(s:within, s:Group(or(s:set, s:other), s:next))
      endif
    endfor
    let s:symbol = s:styles[s:last][1]
    let s:group = s:Group(s:set, s:last)
    execute 'syn region' s:group 'matchgroup=modtextStyleDelimiter'
          \ 'start=+\%(^\|[^[:alnum:]\\]\)\@1<=' . s:symbol . '\S\@=+'
          \ 'end=+\%(\\\)\@1<!\S\@1<=' . s:symbol . '\%($\|[^[:alnum:]]\)\@=+ end=+^\s*$+'
          \ 'skip=+\\.+ keepend' (s:set == s:bit ? '' : 'contained')
          \ 'contains=' . join(s:within, ',')
    let s:shown = join(s:attributes, ',')
    execute 'hi def' s:group 'term=' . s:shown 'cterm=' . s:shown 'gui=' . s:shown
  endfor
endfor
delfunction s:Group
unlet s:styles s:set s:attributes s:index s:last s:bit s:within s:next s:other s:symbol s:group s:shown

" Text between a pair of backticks is literal.  It may begin by naming a processor.
syn region modtextLiteral matchgroup=modtextLiteralDelimiter start=/`\%(``\)\@!/ end=/`/ end=/^\s*$/ keepend contains=modtextLiteralName,@NoSpell
syn match modtextLiteralName /\%(`\)\@1<=\[\h[[:alnum:]_-]*\]\ze / contained

" --- Blocks: %Name[parameters]{body} ----------------------------------------------------------

" A name is only a block's when parameters or a body follow it.
syn match modtextProcessor /%\h[[:alnum:]_-]*\ze[\[{]/ nextgroup=modtextParams,modtextBody contains=@NoSpell
syn region modtextParams matchgroup=modtextBracket start=/\[/ end=/\]/ contained nextgroup=modtextBody contains=modtextString,modtextNumber,modtextParamName,modtextSymbol,modtextComma,@NoSpell
syn region modtextString start=/"/ skip=/\\./ end=/"/ contained contains=modtextEscape
syn match modtextNumber /[-+]\=\<\d\+\%(\.\d\+\)\=\%([eE][-+]\=\d\+\)\=\>/ contained
syn match modtextSymbol /\<\h[[:alnum:]_-]*\>/ contained
syn match modtextParamName /\<\h[[:alnum:]_-]*\ze=/ contained
syn match modtextComma /[,=]/ contained
syn region modtextBody matchgroup=modtextBrace start=/{/ end=/}/ skip=/\\./ contained contains=@modtextInline,modtextBraces,@modtextLines
" Braces within a body which are only text must balance.
syn region modtextBraces start=/{/ end=/}/ skip=/\\./ contained transparent contains=@modtextInline,modtextBraces

" Processors whose bodies are taken exactly as written.
syn match modtextProcessor /%\%(Literal\|LiteralBlock\|escape\|Html\|HtmlBlock\)\ze[\[{]/ nextgroup=modtextRawParams,modtextRawBody
syn region modtextRawParams matchgroup=modtextBracket start=/\[/ end=/\]/ contained nextgroup=modtextRawBody contains=modtextString,modtextNumber,modtextParamName,modtextSymbol,modtextComma,@NoSpell
syn region modtextRawBody matchgroup=modtextBrace start=/{/ end=/}/ skip=/\\[{}\\]/ contained contains=modtextRawBraces,modtextRawEscape,@NoSpell
syn region modtextRawBraces start=/{/ end=/}/ skip=/\\[{}\\]/ contained contains=modtextRawBraces,modtextRawEscape
syn match modtextRawEscape /\\[{}\\]/ contained

" A comment for whoever edits the document, as a block.
syn match modtextCommentProcessor /%Comment\ze[\[{]/ nextgroup=modtextCommentBody
syn region modtextCommentBody matchgroup=modtextCommentProcessor start=/{/ end=/}/ skip=/\\[{}\\]/ contained contains=modtextCommentBraces,modtextTodo,@Spell
syn region modtextCommentBraces start=/{/ end=/}/ skip=/\\[{}\\]/ contained contains=modtextCommentBraces,modtextTodo,@Spell

syn cluster modtextBlock contains=modtextProcessor,modtextCommentProcessor

" --- Lines -----------------------------------------------------------------------------------

" One to six octothorpes and a space begin a heading.
syn match modtextHeadingMark /^\s*#\{1,6}\ze\s/ nextgroup=modtextHeading skipwhite
syn match modtextHeading /.*$/ contained contains=@modtextInline

" A line which begins with a semicolon is a comment.
syn match modtextComment /^\s*;.*$/ contains=modtextTodo,@Spell
syn keyword modtextTodo TODO FIXME XXX NOTE contained

" A marker is a number, a letter or up to three symbols, then a closing parenthesis.  A lone
" octothorpe asks for the item's number.
syn match modtextListMarker /^\s*\%(\d\+\|\a\|\%(\\\=[^[:alnum:][:space:])\\]\|\\\\\)\{1,3}\))\%(\s\|$\)\@=/ contains=@NoSpell

" Three or more backticks open a literal block, which runs to a line of at least as many.
syn region modtextLiteralBlock matchgroup=modtextLiteralDelimiter start=/^\s*\z(`\{3,}\)[^`]*$/ end=/^\s*\z1`*\s*$/ keepend contains=@NoSpell

syn cluster modtextLines contains=modtextHeadingMark,modtextComment,modtextListMarker,modtextLiteralBlock

" Literal blocks which name a language are highlighted as it, for the languages asked for.
if exists('g:modtext_fenced_languages')
  let s:done = {}
  for s:entry in g:modtext_fenced_languages
    let [s:name, s:filetype] = (split(s:entry, '=') + [s:entry])[0:1]
    if has_key(s:done, s:name)
      continue
    endif
    let s:done[s:name] = 1
    let s:group = substitute(s:filetype, '\..*', '', '')
    unlet! b:current_syntax
    try
      execute 'syn include @modtextLanguage_' . s:name 'syntax/' . s:group . '.vim'
    catch /^Vim\%((\a\+)\)\=:E484/
      continue
    endtry
    execute 'syn region modtextLiteralBlock_' . s:name 'matchgroup=modtextLiteralDelimiter'
          \ 'start=/^\s*\z(`\{3,}\)' . escape(s:name, '.\/') . '\s*$/ end=/^\s*\z1`*\s*$/'
          \ 'keepend contains=@modtextLanguage_' . s:name
  endfor
  unlet! s:done s:entry s:name s:filetype s:group
endif

" --- Colours ---------------------------------------------------------------------------------

hi def link modtextEscape            SpecialChar
hi def link modtextStyleDelimiter    Delimiter
" The styles, alone and together, are given their attributes where they are defined.

hi def link modtextLiteral           String
hi def link modtextLiteralBlock      String
hi def link modtextLiteralDelimiter  Delimiter
hi def link modtextLiteralName       Type

hi def link modtextProcessor         Function
hi def link modtextBracket           Delimiter
hi def link modtextBrace             Delimiter
hi def link modtextComma             Delimiter
hi def link modtextString            String
hi def link modtextNumber            Number
hi def link modtextSymbol            Constant
hi def link modtextParamName         Identifier
hi def link modtextRawBody           String
hi def link modtextRawBraces         String
hi def link modtextRawEscape         SpecialChar

hi def link modtextComment           Comment
hi def link modtextCommentProcessor  Comment
hi def link modtextCommentBody       Comment
hi def link modtextCommentBraces     Comment
hi def link modtextTodo              Todo

hi def link modtextHeadingMark       Delimiter
hi def link modtextHeading           Title
hi def link modtextListMarker        Statement

let b:current_syntax = 'modtext'

let &cpo = s:cpo_save
unlet s:cpo_save

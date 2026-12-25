import React from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import SkillsView, { skillPreview, stripSkillFrontmatter } from './SkillsView'

describe('SkillsView workspace display', () => {
  it('displays the active workspace path in the header', () => {
    const html = renderToStaticMarkup(
      <SkillsView
        listSkills={async () => []}
        addSkill={async () => {}}
        deleteSkill={async () => {}}
        workspacePath="/workspace/project"
      />,
    )
    expect(html).toContain('/workspace/project')
    expect(html).toContain('Workspace')
  })

  it('indicates when no workspace is selected', () => {
    const html = renderToStaticMarkup(
      <SkillsView
        listSkills={async () => []}
        addSkill={async () => {}}
        deleteSkill={async () => {}}
        workspacePath=""
      />,
    )
    expect(html).toContain('No active workspace')
  })

  it('strips YAML frontmatter and unescapes quoted skill descriptions', () => {
    const content = [
      '---',
      'name: code-review',
      'description: "Review changes or asks to \\"review since X\\"."',
      '---',
      '',
      '# Code Review',
      '',
      'Run checks.',
    ].join('\n')

    expect(stripSkillFrontmatter(content)).toBe('# Code Review\n\nRun checks.')
    expect(
      skillPreview({
        id: 1,
        name: 'code-review',
        sourcePath: '.agents/skills/code-review/SKILL.md',
        content,
        description: 'Review changes or asks to \\"review since X\\" (path C:\\\\repo).',
      }),
    ).toBe('Review changes or asks to "review since X" (path C:\\repo).')

    const singleQuoted = "---\nname: quote\ndescription: 'It''s a single-quoted skill'\n---\n\nBody"
    expect(
      skillPreview({
        id: 2,
        name: 'quote',
        sourcePath: '.agents/skills/quote/SKILL.md',
        content: singleQuoted,
      }),
    ).toBe("It's a single-quoted skill")
  })
})

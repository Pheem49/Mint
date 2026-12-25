import { describe, expect, it } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import ImageGenCard from './ImageGenCard'
import { OpenArtifactContext } from './openArtifactContext'

const data = { prompt: 'a puppy', images: [{ url: '/api/pictures/puppy.jpg' }] }

describe('ImageGenCard', () => {
  it('makes each generated image a button, opening in Tools where the panel exists', () => {
    const inChat = renderToStaticMarkup(
      <OpenArtifactContext.Provider value={() => {}}>
        <ImageGenCard data={data} />
      </OpenArtifactContext.Provider>,
    )
    const elsewhere = renderToStaticMarkup(<ImageGenCard data={data} />)

    expect(inChat).toContain('aria-label="View full image puppy.jpg"')
    expect(inChat).toContain('title="Open full image in Tools"')
    expect(elsewhere).toContain('title="View full image"')
    // The viewer is only mounted once opened.
    expect(elsewhere).not.toContain('<dialog')
  })
})

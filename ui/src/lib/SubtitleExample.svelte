<script lang="ts">
  // A subtitle at the size and place the player would give it, over whatever
  // is on screen. Held upright, a phone shows it sideways.
  import { config, isIOS, subtitleCss } from './player/config.svelte'
</script>

<div class={['example', { touch: isIOS }]} aria-hidden="true">
  <p style:bottom="{config.subtitles.raise}cqh"><span style={subtitleCss(config.subtitles)}>I'm going to be the Pirate King!</span></p>
</div>

<style>
  .example {
    position: fixed;
    z-index: 100;
    left: 50%;
    top: 50%;
    width: 100vw;
    height: 100vh;
    transform: translate(-50%, -50%);
    container-type: size;
    overflow: hidden;
    /* A little darker, so the subtitle stands out from the settings. */
    background: rgba(0, 0, 0, 0.35);
    /* The finger stays on the slider underneath. */
    pointer-events: none;
    animation: appear 0.15s ease-out;
  }
  @media (orientation: portrait) {
    .example.touch {
      width: 100vh;
      height: 100vw;
      transform: translate(-50%, -50%) rotate(90deg);
    }
  }
  /* WebKit starts from 16px for subtitles, whatever the video's size
     (measured), and leaves a little room under the text. */
  p { position: absolute; left: 0; right: 0; margin: 0; text-align: center; font-size: 16px; line-height: 1.3; }
  span { display: inline-block; margin-bottom: 0.25em; }
  @keyframes appear { from { opacity: 0; } }
</style>

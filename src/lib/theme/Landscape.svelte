<script lang="ts">
  // The block landscape of the Day and Night style: `wide` behind the instance
  // header on Overview, `corner` at the foot of the sidebar while the wide one is
  // not on screen. Always in the DOM and shown by skins.css alone, so a style
  // preview brings it and takes it away like any other colour. Decorative.
  let { place }: { place: 'wide' | 'corner' } = $props();
</script>

<div class="landscape landscape-{place}" aria-hidden="true"><div></div></div>

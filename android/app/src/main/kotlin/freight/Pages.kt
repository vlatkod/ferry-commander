// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.platform.LocalFocusManager
import android.animation.ValueAnimator
import androidx.activity.compose.PredictiveBackHandler
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedContentTransitionScope.SlideDirection
import androidx.compose.animation.core.SeekableTransitionState
import androidx.compose.animation.core.TargetBasedAnimation
import androidx.compose.animation.core.VectorConverter
import androidx.compose.animation.core.rememberTransition
import androidx.compose.animation.core.spring
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.layout.Box
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.clearAndSetSemantics
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive

/**
 * Whether the page around it is the open one. A page that leaves, or that the gesture for going back
 * only shows, is still on the screen, but must not do anything.
 */
val LocalIsOpen = compositionLocalOf { true }

/**
 * One page at a time. A page of a higher level comes in from the end of the line, and leaves that way.
 * Pages of the same level only fade.
 *
 * @param previous where the gesture for going back leads, which shows it on the way. Nothing if it
 *   can't be shown
 * @param canGoBack whether going back is done here, by [onBack]
 * @param key two pages with the same one are the same page with other contents
 * @param content is called for the page that leaves too, whose data may be gone already
 */
@Composable
fun <T : Any> Pages(
    page: T,
    level: (T) -> Int,
    modifier: Modifier = Modifier,
    previous: T? = null,
    canGoBack: Boolean = previous != null,
    onBack: () -> Unit = {},
    key: (T) -> Any = { it },
    content: @Composable (T) -> Unit,
) {
    val state = remember { SeekableTransitionState(page) }
    val isOpen = LocalIsOpen.current
    val now by rememberUpdatedState(page)
    val below by rememberUpdatedState(previous)
    val goBack by rememberUpdatedState(onBack)
    // The page that a finger moves. Something else can open another page meanwhile.
    var moved by remember { mutableStateOf<T?>(null) }
    LaunchedEffect(page, moved == page) { if (moved != page) state.settle(page) }
    PredictiveBackHandler(canGoBack && isOpen) { events ->
        val start = now
        moved = start
        try {
            events.collect { event ->
                val to = below
                // Whoever has turned off animations wants no page to move with the finger either.
                if (now == start && to != null && ValueAnimator.areAnimatorsEnabled()) {
                    try {
                        state.seekTo(event.progress, to)
                    } catch (_: CancellationException) {
                        // Either the gesture has ended, or another page comes in now.
                        currentCoroutineContext().ensureActive()
                    }
                }
            }
            if (now == start) goBack()
        } finally {
            moved = null
        }
    }
    val motion = MaterialTheme.motionScheme
    rememberTransition(state, "pages").AnimatedContent(
        modifier,
        transitionSpec = {
            val way = level(targetState).compareTo(level(initialState))
            val move = if (way == 0) {
                fadeIn(motion.defaultEffectsSpec()) + scaleIn(motion.defaultSpatialSpec(), initialScale = 0.97f) togetherWith
                    fadeOut(motion.fastEffectsSpec())
            } else {
                val direction = if (way > 0) SlideDirection.Start else SlideDirection.End
                slideIntoContainer(direction, motion.defaultSpatialSpec()) { it / 6 } + fadeIn(motion.defaultEffectsSpec()) togetherWith
                    slideOutOfContainer(direction, motion.defaultSpatialSpec()) { it / 6 } + fadeOut(motion.fastEffectsSpec())
            }
            // A page lies on the one that it came from, also when it leaves. So taps reach it until then.
            move.apply { targetContentZIndex = level(targetState).toFloat() }
        },
        contentKey = key,
    ) { one ->
        val isThis = key(one) == key(page)
        CompositionLocalProvider(LocalIsOpen provides (isOpen && isThis)) {
            // Somebody may be typing there.
            val focus = LocalFocusManager.current
            var hasFocus by remember { mutableStateOf(false) }
            LaunchedEffect(isThis) { if (!isThis && hasFocus) focus.clearFocus() }
            // The others look as if they could be used, but neither fingers, keys nor screen readers get there.
            val use = if (isThis) Modifier else Modifier.withoutTouch().onPreviewKeyEvent { true }.clearAndSetSemantics {}
            Box(use.onFocusChanged { hasFocus = it.hasFocus }) { content(one) }
        }
    }
}

/** Ends whatever moves, with this page on the screen. */
private suspend fun <T> SeekableTransitionState<T>.settle(page: T) {
    if (currentState != page) return animateTo(page)
    // It was about to leave, and comes back the same way.
    if (targetState != page && ValueAnimator.areAnimatorsEnabled()) {
        val way = TargetBasedAnimation(spring(), Float.VectorConverter, fraction, 0f)
        var start: Long? = null
        do {
            val now = withFrameNanos { it }
            val time = now - (start ?: now.also { start = it })
            seekTo(way.getValueFromNanos(time).coerceIn(0f, 1f))
        } while (!way.isFinishedFromNanos(time))
    }
    snapTo(page)
}

private fun Modifier.withoutTouch() = pointerInput(Unit) {
    awaitPointerEventScope {
        while (true) awaitPointerEvent(PointerEventPass.Initial).changes.forEach { it.consume() }
    }
}

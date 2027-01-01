// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.animation.ValueAnimator
import androidx.activity.compose.PredictiveBackHandler
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedContentTransitionScope.SlideDirection
import androidx.compose.animation.core.SeekableTransitionState
import androidx.compose.animation.core.animate
import androidx.compose.animation.core.rememberTransition
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.layout.Box
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

/**
 * One page at a time. A page of a higher level comes in from the end of the line, and leaves that way.
 * Pages of the same level only fade.
 *
 * @param previous where the gesture for going back leads, which shows it on the way. Nothing if that
 *   isn't known here
 * @param onBack has to make [previous] the page
 * @param key two pages with the same one are the same page with other contents
 * @param content is called for the page that leaves too, whose data may be gone already
 */
@Composable
fun <T : Any> Pages(
    page: T,
    level: (T) -> Int,
    modifier: Modifier = Modifier,
    previous: T? = null,
    onBack: () -> Unit = {},
    key: (T) -> Any = { it },
    content: @Composable (T) -> Unit,
) {
    val state = remember { SeekableTransitionState(page) }
    val scope = rememberCoroutineScope()
    LaunchedEffect(page) { state.animateTo(page) }
    PredictiveBackHandler(previous != null) { events ->
        try {
            events.collect { event ->
                // Whoever has turned off animations wants no page to move with the finger either.
                if (previous != null && ValueAnimator.areAnimatorsEnabled()) state.seekTo(event.progress, previous)
            }
            onBack()
        } catch (e: CancellationException) {
            scope.launch {
                animate(state.fraction, 0f) { fraction, _ -> launch { if (fraction > 0f) state.seekTo(fraction) else state.snapTo(page) } }
            }
            throw e
        }
    }
    val motion = MaterialTheme.motionScheme
    rememberTransition(state, "pages").AnimatedContent(
        modifier,
        transitionSpec = {
            val way = level(targetState).compareTo(level(initialState))
            if (way == 0) {
                fadeIn(motion.defaultEffectsSpec()) + scaleIn(motion.defaultSpatialSpec(), initialScale = 0.97f) togetherWith
                    fadeOut(motion.fastEffectsSpec())
            } else {
                val direction = if (way > 0) SlideDirection.Start else SlideDirection.End
                slideIntoContainer(direction, motion.defaultSpatialSpec()) { it / 6 } + fadeIn(motion.defaultEffectsSpec()) togetherWith
                    slideOutOfContainer(direction, motion.defaultSpatialSpec()) { it / 6 } + fadeOut(motion.fastEffectsSpec())
            }
        },
        contentKey = key,
    ) { one ->
        // The page that leaves looks the same for a moment, and could still be tapped.
        Box(if (key(one) == key(state.targetState)) Modifier else Modifier.withoutTouch()) { content(one) }
    }
}

private fun Modifier.withoutTouch() = pointerInput(Unit) {
    awaitPointerEventScope {
        while (true) awaitPointerEvent(PointerEventPass.Initial).changes.forEach { it.consume() }
    }
}

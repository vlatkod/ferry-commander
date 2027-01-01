// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import java.util.concurrent.atomic.AtomicBoolean
import android.Manifest.permission
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.provider.Settings
import android.util.Size
import androidx.activity.compose.LocalActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts.RequestPermission
import androidx.camera.compose.CameraXViewfinder
import androidx.camera.core.CameraSelector
import androidx.camera.core.CameraState as CameraXState
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.Preview
import androidx.camera.core.SurfaceRequest
import androidx.camera.core.resolutionselector.ResolutionSelector
import androidx.camera.core.resolutionselector.ResolutionStrategy
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.lifecycle.awaitInstance
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.asFlow
import androidx.lifecycle.compose.LocalLifecycleOwner
import java.util.concurrent.Executors
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.first

enum class CameraState {
    /** Android hasn't asked the person yet. */
    NotAsked,
    Allowed,
    Refused,

    /** It is allowed, but can't be opened now. */
    Broken,

    /** There is none. */
    Missing,
}

/** Asks for the camera, and only once the person wants to scan. */
interface CameraAccess {
    val state: CameraState

    fun ask()

    /** It is allowed, but doesn't work. It is tried again when the person comes back to the app. */
    fun failed()
}

@Composable
fun rememberCameraAccess(memory: Memory): CameraAccess {
    val context = LocalContext.current
    val activity = checkNotNull(LocalActivity.current)
    // The person wants to allow it after all, and Android could explain why the app asks.
    var couldExplain by rememberSaveable { mutableStateOf<Boolean?>(null) }
    fun canExplain() = activity.shouldShowRequestPermissionRationale(permission.CAMERA)

    fun look(): CameraState = when {
        !context.packageManager.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY) -> CameraState.Missing
        context.checkSelfPermission(permission.CAMERA) == PackageManager.PERMISSION_GRANTED -> {
            // "Only this time" is over later, and then the person can be asked again.
            memory.hasRefusedCamera = false
            CameraState.Allowed
        }
        // Android wants an explanation once it was refused, also in its settings.
        memory.hasRefusedCamera || canExplain() -> CameraState.Refused
        else -> CameraState.NotAsked
    }
    var state by remember { mutableStateOf(look()) }
    val question = rememberLauncherForActivityResult(RequestPermission()) { isAllowed ->
        memory.hasRefusedCamera = !isAllowed
        state = look()
        // Then Android has shown no question, because it was answered for good. Only its settings help.
        if (!isAllowed && couldExplain == false && !canExplain()) {
            val page = Uri.fromParts("package", context.packageName, null)
            context.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, page))
        }
        couldExplain = null
    }
    LifecycleResumeEffect(Unit) {
        // The person can come back from Android's settings.
        state = look()
        onPauseOrDispose {}
    }
    return remember(context, question) {
        object : CameraAccess {
            override val state: CameraState get() = state

            override fun ask() {
                // The first time, a refusal is only a refusal.
                couldExplain = if (state == CameraState.Refused) canExplain() else null
                question.launch(permission.CAMERA)
            }

            override fun failed() {
                state = CameraState.Broken
            }
        }
    }
}

/**
 * Shows what the camera sees, and looks for codes in it.
 *
 * @param onText gets every code that is found, on another thread, and returns whether to stop
 */
@Composable
fun Scanner(onText: (String) -> Boolean, onFailure: () -> Unit, modifier: Modifier = Modifier) {
    val context = LocalContext.current
    val owner = LocalLifecycleOwner.current
    val found by rememberUpdatedState(onText)
    val failed by rememberUpdatedState(onFailure)
    var surface by remember { mutableStateOf<SurfaceRequest?>(null) }
    // After a code, somebody can come back to scan another one.
    val isDone = remember { AtomicBoolean() }
    val isOpen = LocalIsOpen.current
    LaunchedEffect(isOpen) { if (isOpen) isDone.set(false) }
    LaunchedEffect(owner) {
        val thread = Executors.newSingleThreadExecutor()
        try {
            val cameras = ProcessCameraProvider.awaitInstance(context)
            val preview = Preview.Builder().build().apply { setSurfaceProvider { surface = it } }
            val pictures = ImageAnalysis.Builder()
                .setResolutionSelector(ResolutionSelector.Builder().setResolutionStrategy(Sharp).build())
                .build()
            val reader = CodeReader()
            pictures.setAnalyzer(thread) { picture ->
                picture.use {
                    val light = it.planes[0]
                    val text = if (isDone.get()) null else reader.read(light.buffer, light.rowStride, it.width, it.height)
                    if (text != null) isDone.set(found(text))
                }
            }
            val back = CameraSelector.DEFAULT_BACK_CAMERA
            try {
                val camera = cameras.bindToLifecycle(
                    owner,
                    if (cameras.hasCamera(back)) back else CameraSelector.DEFAULT_FRONT_CAMERA,
                    preview,
                    pictures,
                )
                camera.cameraInfo.cameraState.asFlow().first { it.error?.isLasting == true }
                failed()
            } finally {
                cameras.unbind(preview, pictures)
            }
        } catch (end: CancellationException) {
            throw end
        } catch (_: Exception) {
            // Cameras fail in many ways, and each maker has its own.
            failed()
        } finally {
            thread.shutdown()
        }
    }
    surface?.let { CameraXViewfinder(it, modifier) }
}

/** Without these, CameraX tries again by itself, and that helps. */
private val CameraXState.StateError.isLasting: Boolean
    get() = type == CameraXState.ErrorType.CRITICAL ||
        code == CameraXState.ERROR_CAMERA_IN_USE ||
        code == CameraXState.ERROR_MAX_CAMERAS_IN_USE

/** Enough for the small squares of a code in a terminal. */
private val Sharp = ResolutionStrategy(Size(1280, 720), ResolutionStrategy.FALLBACK_RULE_CLOSEST_HIGHER_THEN_LOWER)

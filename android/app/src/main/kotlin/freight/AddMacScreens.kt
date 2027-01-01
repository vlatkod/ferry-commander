// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.activity.compose.BackHandler
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.keepScreenOn
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.error
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import freight.commander.R
import freight.core.PairingProblem
import kotlinx.coroutines.delay

/** Everything between "Scan a Mac" and a Mac in the list. */
@Composable
fun AddMacScreen(macs: MacList, access: FileAccess, camera: CameraAccess, phoneName: String) {
    BackHandler(LocalIsOpen.current) { macs.back() }
    // It is over before the page has left.
    var last by remember { mutableStateOf(macs.adding) }
    SideEffect { macs.adding?.let { last = it } }
    (macs.adding ?: last)?.let { now ->
        Pages(now, level = { step(it) }, key = { it::class }) { AddingPage(it, macs, access, camera, phoneName) }
    }
}

/** How far the person has come. */
private fun step(adding: Adding): Int = when (adding) {
    Adding.Scan -> 0
    Adding.Type -> 1
    is Adding.Agree -> 2
    Adding.Asking -> 3
    is Adding.Compare -> 4
    is Adding.Waiting -> 5
    is Adding.Failed -> 6
}

@Composable
private fun AddingPage(adding: Adding, macs: MacList, access: FileAccess, camera: CameraAccess, phoneName: String) {
    when (adding) {
        Adding.Scan -> ScanPage(macs, camera)
        Adding.Type -> AddressPage(macs)
        is Adding.Agree -> AgreePage(macs, access)
        Adding.Asking -> Waiting(macs, stringResource(R.string.asking), digits = null, body = null)
        is Adding.Compare -> ComparePage(macs, adding.digits)
        is Adding.Waiting ->
            Waiting(macs, stringResource(R.string.allow_title), adding.digits, stringResource(R.string.allow_body, phoneName))
        is Adding.Failed -> FailedPage(macs, adding)
    }
}

/** A page with a way out at the top. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun CloseBar(onClose: () -> Unit, title: String = "") {
    TopAppBar(
        title = { if (title.isNotEmpty()) Text(title, Modifier.semantics { heading() }) },
        navigationIcon = {
            IconButton(onClose) { Icon(painterResource(R.drawable.ic_close), stringResource(R.string.close)) }
        },
    )
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun BackBar(onBack: () -> Unit) {
    TopAppBar(
        title = {},
        navigationIcon = {
            IconButton(onBack) { Icon(painterResource(R.drawable.ic_back), stringResource(R.string.back)) }
        },
    )
}

@Composable
private fun Choice(@StringRes text: Int, onClick: () -> Unit) {
    TextButton(onClick, Modifier.fillMaxWidth()) { Text(stringResource(text)) }
}

@Composable
private fun MainChoice(@StringRes text: Int, isEnabled: Boolean = true, onClick: () -> Unit) {
    Button(onClick, Modifier.fillMaxWidth(), isEnabled) { Text(stringResource(text)) }
}

@Composable
private fun ScanPage(macs: MacList, camera: CameraAccess) {
    // The person has just said that they want to scan.
    LaunchedEffect(Unit) { if (camera.state == CameraState.NotAsked) camera.ask() }
    if (camera.state != CameraState.NotAsked && camera.state != CameraState.Allowed) {
        val isMissing = camera.state != CameraState.Refused
        Step(
            stringResource(R.string.scan_cant),
            topBar = { CloseBar(macs::close) },
            actions = {
                MainChoice(R.string.scan_type, onClick = macs::type)
                if (!isMissing) Choice(R.string.scan_allow, camera::ask)
            },
        ) {
            Badge(R.drawable.ic_camera, isWarning = true)
            Title(stringResource(R.string.scan_cant))
            Explanation(stringResource(if (isMissing) R.string.scan_none else R.string.scan_off))
        }
        return
    }
    val title = stringResource(R.string.scan_title)
    val isLarge = isLargeText()
    Scaffold(
        Modifier.keepScreenOn().semantics { paneTitle = title },
        // The bar has only room for one line.
        topBar = { CloseBar(macs::close, if (isLarge) "" else title) },
    ) { insets ->
        Column(
            Modifier.fillMaxSize().padding(insets).padding(horizontal = 24.dp, vertical = 16.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            if (isLarge) Title(title)
            Box(
                Modifier.weight(1f).fillMaxWidth().clip(RoundedCornerShape(24.dp)).background(Color.Black),
                contentAlignment = Alignment.Center,
            ) {
                if (camera.state == CameraState.Allowed) {
                    Scanner(macs::scanned, camera::failed, Modifier.fillMaxSize())
                    Frame()
                }
            }
            Explanation(stringResource(R.string.scan_hint), centered = true)
            Choice(R.string.scan_cant, macs::type)
        }
    }
}

/** Only a hint for the hand: codes are found in the whole picture. */
@Composable
private fun Frame() {
    Canvas(Modifier.fillMaxSize()) {
        val edge = size.minDimension * 0.7f
        val start = center - Offset(edge / 2, edge / 2)
        val round = CornerRadius(24.dp.toPx())
        val length = edge * 0.22f
        // Only the corners of it.
        val corners = Path().apply {
            for (x in listOf(0f, edge - length)) for (y in listOf(0f, edge - length)) addRect(Rect(start + Offset(x, y), Size(length, length)).inflate(4.dp.toPx()))
        }
        clipPath(corners) { drawRoundRect(Color.White, start, Size(edge, edge), round, Stroke(4.dp.toPx())) }
    }
}

@Composable
private fun AddressPage(macs: MacList) {
    var text by rememberSaveable { mutableStateOf("") }
    var isWrong by rememberSaveable { mutableStateOf(false) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    fun done() {
        isWrong = !macs.typed(text)
    }
    Step(
        stringResource(R.string.address_title),
        topBar = { BackBar(macs::back) },
        actions = { MainChoice(R.string.next, onClick = ::done) },
        modifier = Modifier.imePadding(),
    ) {
        Title(stringResource(R.string.address_title))
        Explanation(stringResource(R.string.address_body))
        val wrong = stringResource(R.string.address_wrong)
        OutlinedTextField(
            text,
            {
                text = it
                isWrong = false
            },
            // Otherwise only "Invalid input" is spoken.
            Modifier.fillMaxWidth().focusRequester(focus).semantics { if (isWrong) error(wrong) },
            // Numbers with points are read from the left in every language. The texts around them aren't.
            textStyle = LocalTextStyle.current.copy(textDirection = TextDirection.Ltr),
            label = { Text(stringResource(R.string.address_label)) },
            supportingText = {
                Text(if (isWrong) wrong else stringResource(R.string.address_help))
            },
            isError = isWrong,
            singleLine = true,
            // The usual keyboard for numbers has no colon on many phones.
            keyboardOptions = KeyboardOptions(
                autoCorrectEnabled = false,
                keyboardType = KeyboardType.Uri,
                imeAction = ImeAction.Done,
            ),
            keyboardActions = KeyboardActions(onDone = { done() }),
        )
    }
}

@Composable
private fun AgreePage(macs: MacList, access: FileAccess) {
    val title = stringResource(
        when (access) {
            FileAccess.AllFiles -> R.string.agree_all
            FileAccess.Photos -> R.string.agree_photos
            FileAccess.ChosenPhotos -> R.string.agree_chosen
            FileAccess.Nothing -> R.string.agree_nothing
        },
    )
    Step(
        title,
        topBar = { BackBar(macs::back) },
        actions = {
            MainChoice(if (access == FileAccess.Nothing) R.string.next else R.string.agree_yes, onClick = macs::agree)
            Choice(R.string.cancel, macs::close)
        },
    ) {
        Badge(R.drawable.ic_mac)
        Title(title)
        Explanation(
            stringResource(
                when (access) {
                    FileAccess.AllFiles -> R.string.agree_all_body
                    FileAccess.Photos, FileAccess.ChosenPhotos -> R.string.agree_photos_body
                    FileAccess.Nothing -> R.string.agree_nothing_body
                },
            ),
        )
        Explanation(stringResource(R.string.agree_own))
    }
}

@Composable
private fun ComparePage(macs: MacList, digits: String) {
    // The button is where "Give access" was. A second tap on that one must not confirm digits that
    // nobody has read.
    var isRead by remember(digits) { mutableStateOf(false) }
    LaunchedEffect(digits) {
        delay(1_500)
        isRead = true
    }
    Step(
        stringResource(R.string.compare_title),
        topBar = { CloseBar(macs::close) },
        actions = {
            MainChoice(R.string.compare_yes, isRead) { macs.compared(true) }
            TextButton(
                { macs.compared(false) },
                Modifier.fillMaxWidth(),
                colors = ButtonDefaults.textButtonColors(contentColor = MaterialTheme.colorScheme.error),
            ) { Text(stringResource(R.string.compare_no)) }
        },
        modifier = Modifier.keepScreenOn(),
    ) {
        Title(stringResource(R.string.compare_title))
        Digits(digits)
        Explanation(stringResource(R.string.compare_body))
    }
}

@Composable
private fun Waiting(macs: MacList, title: String, digits: String?, body: String?) {
    Step(
        title,
        topBar = { CloseBar(macs::close) },
        actions = { Choice(R.string.cancel, macs::close) },
        // The person may walk to the Mac now, and turning the screen off would end it.
        modifier = Modifier.keepScreenOn(),
        centered = true,
    ) {
        Title(title)
        if (digits != null) Digits(digits)
        if (body != null) Explanation(body)
        Loading()
    }
}

/** In two groups, which are easier to compare, and spoken one by one. */
@Composable
private fun Digits(digits: String) {
    val spoken = digits.toList().joinToString(" ")
    CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) {
        Text(
            digits.chunked(3).joinToString(" "),
            Modifier.fillMaxWidth().background(MaterialTheme.colorScheme.primaryContainer, RoundedCornerShape(28.dp))
                .padding(horizontal = 8.dp, vertical = 32.dp).semantics { contentDescription = spoken },
            color = MaterialTheme.colorScheme.onPrimaryContainer,
            fontWeight = FontWeight.SemiBold,
            // All digits are equally wide.
            style = MaterialTheme.typography.displayLarge.copy(fontFeatureSettings = "tnum"),
            textAlign = TextAlign.Center,
        )
    }
}

private class Failure(
    @DrawableRes val icon: Int,
    @StringRes val title: Int,
    @StringRes val body: Int,
    val points: List<Int> = emptyList(),
)

private fun explain(problem: PairingProblem): Failure = when (problem) {
    is PairingProblem.Expired -> Failure(R.drawable.ic_clock, R.string.expired_title, R.string.expired_body)
    is PairingProblem.NotOpen -> Failure(R.drawable.ic_clock, R.string.closed_title, R.string.closed_body)
    is PairingProblem.OtherWay -> Failure(R.drawable.ic_mac, R.string.other_way_title, R.string.other_way_body)
    is PairingProblem.Busy -> Failure(R.drawable.ic_clock, R.string.busy_title, R.string.busy_body)
    is PairingProblem.Declined -> Failure(R.drawable.ic_lock, R.string.denied_title, R.string.denied_body)
    is PairingProblem.Cancelled -> Failure(R.drawable.ic_mac, R.string.cancelled_title, R.string.cancelled_body)
    is PairingProblem.CodeSeen -> Failure(R.drawable.ic_lock, R.string.seen_title, R.string.seen_body)
    is PairingProblem.NotPrivate -> Failure(R.drawable.ic_lock, R.string.unsafe_title, R.string.unsafe_body)
    is PairingProblem.TooMany -> Failure(R.drawable.ic_lock, R.string.many_title, R.string.many_body)
    is PairingProblem.NotSaved -> Failure(R.drawable.ic_mac, R.string.unsaved_title, R.string.unsaved_body)
    is PairingProblem.Elsewhere -> Failure(R.drawable.ic_wifi_off, R.string.elsewhere_title, R.string.elsewhere_body)
    is PairingProblem.NoNetwork -> Failure(R.drawable.ic_wifi_off, R.string.offline_title, R.string.offline_body)
    is PairingProblem.Blocked -> Failure(R.drawable.ic_wifi_off, R.string.blocked_title, R.string.blocked_body, BLOCKED)
    is PairingProblem.OtherDevice -> Failure(R.drawable.ic_mac, R.string.other_title, R.string.other_body)
    is PairingProblem.UpdatePhone -> Failure(R.drawable.ic_download, R.string.update_phone_title, R.string.update_phone_body)
    is PairingProblem.UpdateMac -> Failure(R.drawable.ic_download, R.string.update_mac_title, R.string.update_mac_body)
    is PairingProblem.Lost -> Failure(R.drawable.ic_wifi_off, R.string.lost_title, R.string.lost_body)
    is PairingProblem.Key -> Failure(R.drawable.ic_lock, R.string.key_title, R.string.mac_no_key)
}

@Composable
private fun FailedPage(macs: MacList, failed: Adding.Failed) {
    val failure = explain(failed.problem)
    Step(
        stringResource(failure.title),
        topBar = { CloseBar(macs::close) },
        actions = {
            // The Mac may show the other of the two now.
            val hasBoth = failed.problem is PairingProblem.OtherWay
            if (failed.isCode || hasBoth) {
                MainChoice(R.string.scan_again) { macs.add() }
                if (hasBoth) Choice(R.string.scan_type) { macs.add(withCode = false) }
            } else {
                MainChoice(R.string.scan_type) { macs.add(withCode = false) }
            }
            Choice(R.string.close, macs::close)
        },
    ) {
        Badge(failure.icon, isWarning = true)
        Title(stringResource(failure.title))
        Explanation(stringResource(failure.body))
        Points(failure.points)
    }
}
